use super::*;
use crate::events::OscArg;
use crate::vj::{EffectTarget, VjOp, apply};
use crate::vj_feedback::PadState;
use crate::vj_mapping::{Command, Follow, MidiKind, Plan, Source, Target};
use crate::{Project, ProjectMode};
use xhape_core::FrameRate;

/// A VJ show with `n` layers, `l0` at the bottom.
fn show(n: usize) -> Project {
    let mut ids = (0..).map(|n| format!("id{n}"));
    let mut project = Project::new("Show", FrameRate::Fps25);
    project.mode = ProjectMode::Vj;
    project.vj = Vj::starting(|| ids.next().unwrap());
    for (i, layer) in project.vj.layers.iter_mut().enumerate() {
        layer.id = format!("l{i}");
    }
    for i in project.vj.layers.len()..n {
        project.vj.layers.push(Layer::new(format!("l{i}"), false));
    }
    project
}

fn run(project: &mut Project, op: VjOp) -> Result<()> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    apply(project, op, || {
        format!("new{}", NEXT.fetch_add(1, Ordering::Relaxed))
    })?;
    project.validate()
}

/// The layers bottom first, those in a group starred.
fn order(project: &Project) -> Vec<String> {
    project
        .vj
        .layers
        .iter()
        .map(|l| match &l.group {
            Some(_) => format!("{}*", l.id),
            None => l.id.clone(),
        })
        .collect()
}

fn group(project: &mut Project, layers: &[&str]) -> String {
    let layers = layers.iter().map(|l| (*l).to_owned()).collect();
    let old: Vec<_> = project.vj.groups.iter().map(|g| g.id.clone()).collect();
    run(project, VjOp::GroupLayers { layers }).unwrap();
    let new = |g: &&Group| !old.contains(&g.id);
    project.vj.groups.iter().find(new).unwrap().id.clone()
}

#[test]
fn grouping_layers_should_gather_them_where_the_lowest_is() {
    let mut project = show(5);
    let id = group(&mut project, &["l3", "l1"]);
    assert_eq!(order(&project), ["l0", "l1*", "l3*", "l2", "l4"]);
    assert_eq!(project.vj.groups[0].id, id);
    assert_eq!(project.vj.group_layers(&id).count(), 2);
}

#[test]
fn grouping_should_refuse_nothing_and_a_layer_that_is_not_there() {
    let mut project = show(3);
    assert!(run(&mut project, VjOp::GroupLayers { layers: vec![] }).is_err());
    let ghost = VjOp::GroupLayers {
        layers: vec!["ghost".into()],
    };
    assert!(run(&mut project, ghost).is_err());
    assert!(project.vj.groups.is_empty());
}

#[test]
fn layers_taken_into_a_new_group_should_leave_their_old_ones_and_an_empty_group_should_go() {
    let mut project = show(4);
    group(&mut project, &["l0", "l1"]);
    let kept = group(&mut project, &["l2", "l3"]);
    // They share no group, so the new one is in none.
    let new = group(&mut project, &["l0", "l1", "l2"]);
    let groups: Vec<_> = project.vj.groups.iter().map(|g| g.id.clone()).collect();
    assert_eq!(groups, [new.clone(), kept], "the first group is gone");
    assert_eq!(project.vj.group_layers(&new).count(), 3);
    assert!(project.vj.groups.iter().all(|g| g.parent.is_none()));
}

#[test]
fn a_layer_should_join_a_group_on_top_and_leave_above_it() {
    let mut project = show(4);
    let id = group(&mut project, &["l1", "l2"]);
    let join = VjOp::LayerGroup {
        layer: "l0".into(),
        group: Some(id),
        to: None,
    };
    run(&mut project, join).unwrap();
    assert_eq!(order(&project), ["l1*", "l2*", "l0*", "l3"]);
    let leave = VjOp::LayerGroup {
        layer: "l1".into(),
        group: None,
        to: None,
    };
    run(&mut project, leave).unwrap();
    assert_eq!(order(&project), ["l2*", "l0*", "l1", "l3"]);
}

#[test]
fn a_layer_dropped_at_a_place_should_go_there_in_its_group() {
    let mut project = show(4);
    let id = group(&mut project, &["l1", "l2"]);
    let drop = VjOp::LayerGroup {
        layer: "l3".into(),
        group: Some(id),
        to: Some(1),
    };
    run(&mut project, drop).unwrap();
    assert_eq!(order(&project), ["l0", "l3*", "l1*", "l2*"]);
}

#[test]
fn the_last_layer_leaving_a_group_should_leave_an_empty_one_in_its_place() {
    let mut project = show(3);
    let id = group(&mut project, &["l1"]);
    let leave = VjOp::LayerGroup {
        layer: "l1".into(),
        group: None,
        to: None,
    };
    run(&mut project, leave).unwrap();
    assert_eq!(project.vj.layers.len(), 4);
    assert_eq!(project.vj.group_layers(&id).count(), 1);
    let fresh = project.vj.group_layers(&id).next().unwrap();
    assert!(fresh.clips.is_empty() && fresh.id != "l1");
}

#[test]
fn ungrouping_should_keep_the_layers_and_drop_the_group() {
    let mut project = show(3);
    let id = group(&mut project, &["l0", "l1"]);
    run(&mut project, VjOp::Ungroup { group: id.clone() }).unwrap();
    assert!(project.vj.groups.is_empty());
    assert_eq!(order(&project), ["l0", "l1", "l2"]);
    assert!(run(&mut project, VjOp::Ungroup { group: id }).is_err());
}

#[test]
fn removing_the_last_layer_of_a_group_should_remove_the_group() {
    let mut project = show(3);
    group(&mut project, &["l1"]);
    run(&mut project, VjOp::RemoveLayer { layer: "l1".into() }).unwrap();
    assert!(project.vj.groups.is_empty());
}

#[test]
fn moving_a_layer_into_a_group_should_join_it_and_moving_it_away_should_leave() {
    let mut project = show(5);
    group(&mut project, &["l1", "l2", "l3"]);
    let to = |layer: &str, to| VjOp::MoveLayer {
        layer: layer.into(),
        to,
    };
    run(&mut project, to("l0", 2)).unwrap();
    assert_eq!(order(&project), ["l1*", "l2*", "l0*", "l3*", "l4"]);
    run(&mut project, to("l0", 5)).unwrap();
    assert_eq!(order(&project), ["l1*", "l2*", "l3*", "l4", "l0"]);
}

#[test]
fn an_edit_should_be_undone_by_the_project_it_started_from() {
    let mut session = crate::Session::default();
    let project = session.new_project_of("Show", FrameRate::Fps25, ProjectMode::Vj);
    let layers: Vec<String> = project.vj.layers.iter().map(|l| l.id.clone()).collect();
    let grouped = session
        .edit_vj(VjOp::GroupLayers { layers })
        .unwrap()
        .project;
    assert_eq!(grouped.vj.groups.len(), 1);
    session.update(project.clone()).unwrap();
    assert_eq!(*session.grid_shared().unwrap(), project.vj);
    assert!(session.grid_shared().unwrap().groups.is_empty());
}

#[test]
fn the_group_levels_should_be_brought_into_range_and_the_switches_set() {
    let mut project = show(2);
    let id = group(&mut project, &["l0"]);
    let ops = [
        VjOp::GroupMaster {
            group: id.clone(),
            value: 3.0,
        },
        VjOp::GroupOpacity {
            group: id.clone(),
            value: -1.0,
        },
        VjOp::GroupBypass {
            group: id.clone(),
            on: true,
        },
        VjOp::GroupSolo {
            group: id.clone(),
            on: true,
        },
        VjOp::GroupCollapse {
            group: id.clone(),
            on: true,
        },
        VjOp::GroupBlend {
            group: id.clone(),
            blend: Blend::Add,
        },
        VjOp::RenameGroup {
            group: id.clone(),
            name: " Back ".into(),
        },
    ];
    for op in ops {
        run(&mut project, op).unwrap();
    }
    let g = &project.vj.groups[0];
    assert_eq!((g.master, g.opacity), (1.0, 0.0));
    assert!(g.bypass && g.solo && g.collapsed);
    assert_eq!((g.blend, g.name.as_deref()), (Blend::Add, Some("Back")));
    let nan = VjOp::GroupMaster {
        group: id,
        value: f32::NAN,
    };
    assert!(run(&mut project, nan).is_err());
}

#[test]
fn validation_should_refuse_a_broken_group() {
    let mut project = show(5);
    let id = group(&mut project, &["l1", "l2"]);
    let mut apart = project.clone();
    apart.vj.layers[4].group = Some(id.clone());
    assert!(apart.validate().is_err(), "not next to the others");
    let mut unknown = project.clone();
    unknown.vj.layers[0].group = Some("ghost".into());
    assert!(unknown.validate().is_err());
    let mut empty = project.clone();
    empty.vj.groups.push(Group::new("lonely".into()));
    assert!(empty.validate().is_err(), "a group has a layer");
    let mut repeated = project.clone();
    repeated.vj.groups.push(Group::new(id));
    assert!(repeated.validate().is_err());
    let mut loud = project.clone();
    loud.vj.groups[0].opacity = 1.5;
    assert!(loud.validate().is_err());
    let mut clash = project.clone();
    clash.vj.groups[0].id = "l0".into();
    for layer in &mut clash.vj.layers {
        if layer.group.is_some() {
            layer.group = Some("l0".into());
        }
    }
    assert!(clash.validate().is_err(), "the id of a layer");
    project.validate().unwrap();
}

#[test]
fn a_group_should_take_effects_but_not_the_ones_for_the_composition() {
    let mut project = show(2);
    let id = group(&mut project, &["l0"]);
    let add = |kind: &str| VjOp::AddEffect {
        target: EffectTarget::Group(id.clone()),
        kind: kind.into(),
    };
    run(&mut project, add("blur")).unwrap();
    assert!(run(&mut project, add("feedback")).is_err());
    let effect = project.vj.groups[0].effects[0].id.clone();
    assert!(project.vj.find_effect(&effect).is_some());
    run(&mut project, VjOp::RemoveEffect { effect }).unwrap();
    assert!(project.vj.groups[0].effects.is_empty());
}

#[test]
fn a_solo_on_a_group_should_show_its_layers_and_one_on_a_layer_only_that_layer() {
    let mut project = show(4);
    let id = group(&mut project, &["l1", "l2"]);
    let vj = &mut project.vj;
    assert!(vj.layers.iter().all(|l| vj.solo_lets(l)));
    vj.group_mut(&id).unwrap().solo = true;
    let lets: Vec<bool> = vj.layers.iter().map(|l| vj.solo_lets(l)).collect();
    assert_eq!(lets, [false, true, true, false]);
    vj.group_mut(&id).unwrap().solo = false;
    vj.layers[1].solo = true;
    let lets: Vec<bool> = vj.layers.iter().map(|l| vj.solo_lets(l)).collect();
    assert_eq!(lets, [false, true, false, false]);
}

#[test]
fn a_file_without_groups_should_open_with_none_and_one_with_groups_should_keep_them() {
    let old = r#"{"layers":[{"id":"a"},{"id":"b"}],"decks":[],"deck":""}"#;
    let vj: Vj = serde_json::from_str(old).unwrap();
    assert!(vj.groups.is_empty() && vj.layers.iter().all(|l| l.group.is_none()));
    let json = serde_json::to_value(&vj).unwrap();
    assert!(json.get("groups").is_none() && json["layers"][0].get("group").is_none());
    let mut project = show(3);
    group(&mut project, &["l0", "l1"]);
    let json = serde_json::to_string(&project.vj).unwrap();
    let back: Vj = serde_json::from_str(&json).unwrap();
    assert_eq!(back, project.vj);
}

fn midi(number: u8) -> Source {
    Source::Midi {
        port: Some("APC40 mkII".into()),
        channel: 1,
        kind: MidiKind::Note,
        number,
    }
}

#[test]
fn a_group_should_answer_to_resolumes_osc_addresses_by_its_place() {
    let mut project = show(4);
    let first = group(&mut project, &["l0", "l1"]);
    let second = group(&mut project, &["l3"]);
    let vj = &project.vj;
    let osc = |address: &str, value: f32| {
        crate::vj_mapping::osc_command(vj, address, &[OscArg::Float(value)])
    };
    assert_eq!(
        osc("/composition/groups/1/master", 0.5),
        Some((
            Target::GroupMaster {
                group: first.clone()
            },
            Command::Value(0.5)
        ))
    );
    assert_eq!(
        osc("/composition/groups/2/video/opacity", 0.25),
        Some((
            Target::GroupOpacity {
                group: second.clone()
            },
            Command::Value(0.25)
        ))
    );
    assert_eq!(
        osc("/composition/groups/1/bypassed", 1.0),
        Some((Target::GroupBypass { group: first }, Command::Switch(true)))
    );
    assert_eq!(
        osc("/composition/groups/2/solo", 0.0),
        Some((Target::GroupSolo { group: second }, Command::Switch(false)))
    );
    assert!(osc("/composition/groups/3/master", 0.5).is_none());
}

#[test]
fn group_targets_should_edit_the_group_and_light_the_pad() {
    let mut project = show(3);
    let id = group(&mut project, &["l0"]);
    let bypass = Target::GroupBypass { group: id.clone() };
    let master = Target::GroupMaster { group: id.clone() };
    for (n, target) in [bypass.clone(), master.clone()].into_iter().enumerate() {
        let source = midi(n as u8 + 1);
        run(&mut project, VjOp::AddMapping { source, target }).unwrap();
    }
    let vj = &project.vj;
    assert_eq!(
        crate::vj_mapping::plan(vj, &bypass, Command::Toggle),
        Some(Plan::Edit(VjOp::GroupBypass {
            group: id.clone(),
            on: true
        }))
    );
    assert_eq!(
        crate::vj_mapping::plan(vj, &master, Command::Value(0.3)),
        Some(Plan::Edit(VjOp::GroupMaster {
            group: id.clone(),
            value: 0.3
        }))
    );
    assert_eq!(master.range(vj), Some((0.0, 1.0)));
    let lit = |vj: &Vj| crate::vj_feedback::pads(vj, &|_| false, false, false);
    assert_eq!(lit(vj)[0].state, PadState::Off);
    let on = VjOp::GroupBypass {
        group: id,
        on: true,
    };
    run(&mut project, on).unwrap();
    assert_eq!(lit(&project.vj)[0].state, PadState::On);
}

#[test]
fn a_group_mapping_should_follow_its_place_when_the_group_changes() {
    let mut project = show(3);
    let id = group(&mut project, &["l0"]);
    let add = VjOp::AddMapping {
        source: midi(1),
        target: Target::GroupMaster { group: id.clone() },
    };
    run(&mut project, add).unwrap();
    assert_eq!(project.vj.mappings[0].follow, Follow::Position);
    run(&mut project, VjOp::Ungroup { group: id }).unwrap();
    assert!(project.vj.mappings[0].parked, "no group fills the slot");
    let again = group(&mut project, &["l1"]);
    let m = &project.vj.mappings[0];
    assert!(!m.parked);
    assert_eq!(m.target, Target::GroupMaster { group: again });
}

#[test]
fn a_group_moves_past_the_layer_or_the_whole_group_next_to_it() {
    let mut project = show(6);
    // l1 and l2 in a group, l4 and l5 in another one; l0 and l3 are alone.
    run(
        &mut project,
        VjOp::GroupLayers {
            layers: vec!["l1".into(), "l2".into()],
        },
    )
    .unwrap();
    run(
        &mut project,
        VjOp::GroupLayers {
            layers: vec!["l4".into(), "l5".into()],
        },
    )
    .unwrap();
    let low = project.vj.layers[1].group.clone().unwrap();
    let high = project.vj.layers[4].group.clone().unwrap();
    assert_eq!(order(&project), ["l0", "l1*", "l2*", "l3", "l4*", "l5*"]);
    let up = |group: &str, up| VjOp::MoveGroup {
        group: group.into(),
        up,
    };
    run(&mut project, up(&low, true)).unwrap();
    assert_eq!(order(&project), ["l0", "l3", "l1*", "l2*", "l4*", "l5*"]);
    // The next one is a whole group: it goes past both of its layers.
    run(&mut project, up(&low, true)).unwrap();
    assert_eq!(order(&project), ["l0", "l3", "l4*", "l5*", "l1*", "l2*"]);
    // At the top it stays; down goes back the same way.
    run(&mut project, up(&low, true)).unwrap();
    assert_eq!(order(&project), ["l0", "l3", "l4*", "l5*", "l1*", "l2*"]);
    run(&mut project, up(&low, false)).unwrap();
    run(&mut project, up(&low, false)).unwrap();
    run(&mut project, up(&low, false)).unwrap();
    assert_eq!(order(&project), ["l1*", "l2*", "l0", "l3", "l4*", "l5*"]);
    run(&mut project, up(&high, false)).unwrap();
    assert_eq!(order(&project), ["l1*", "l2*", "l0", "l4*", "l5*", "l3"]);
    assert!(run(&mut project, up("nope", true)).is_err());
}

/// The layers bottom first, each with the names of the groups it is in: `l0:a.b` is in `b`, which is in `a`.
fn paths(project: &Project) -> Vec<String> {
    let vj = &project.vj;
    let name = |id: &String| vj.group(id).and_then(|g| g.name.clone()).unwrap();
    vj.layers
        .iter()
        .map(|l| {
            let path: Vec<_> = vj.path(l).iter().map(name).collect();
            format!("{}:{}", l.id, path.join("."))
        })
        .collect()
}

/// Groups `layers` under `name`; the id of the group.
fn named(project: &mut Project, name: &str, layers: &[&str]) -> String {
    let id = group(project, layers);
    let op = VjOp::RenameGroup {
        group: id.clone(),
        name: name.into(),
    };
    run(project, op).unwrap();
    id
}

/// Five layers: `a` holds l1, l2 and l3, and `b`, inside it, l2.
fn nested() -> (Project, String, String) {
    let mut project = show(5);
    let a = named(&mut project, "a", &["l1", "l2", "l3"]);
    let b = named(&mut project, "b", &["l2"]);
    (project, a, b)
}

#[test]
fn a_group_made_of_layers_of_a_group_should_be_inside_it() {
    let (project, a, b) = nested();
    assert_eq!(paths(&project), ["l0:", "l1:a", "l2:a.b", "l3:a", "l4:"]);
    assert_eq!(project.vj.group(&b).unwrap().parent, Some(a.clone()));
    // The outer one is listed first, and holds the layers of the inner one too.
    assert_eq!(project.vj.groups[0].id, a);
    assert_eq!(project.vj.group_layers(&a).count(), 3);
}

#[test]
fn solo_should_reach_through_the_groups() {
    let (mut project, a, b) = nested();
    let shows = |project: &Project| {
        let vj = &project.vj;
        let lets = vj.layers.iter().filter(|l| vj.solo_lets(l));
        lets.map(|l| l.id.clone()).collect::<Vec<_>>()
    };
    let solo = |group: &str, on| VjOp::GroupSolo {
        group: group.into(),
        on,
    };
    run(&mut project, solo(&b, true)).unwrap();
    assert_eq!(shows(&project), ["l2"]);
    run(&mut project, solo(&a, true)).unwrap();
    assert_eq!(shows(&project), ["l1", "l2", "l3"]);
}

#[test]
fn a_group_should_go_into_another_and_out_with_its_layers() {
    let mut project = show(5);
    let a = named(&mut project, "a", &["l0", "l1"]);
    let b = named(&mut project, "b", &["l3", "l4"]);
    let into = |group: &str, parent: Option<&String>| VjOp::GroupInto {
        group: group.into(),
        parent: parent.cloned(),
    };
    run(&mut project, into(&b, Some(&a))).unwrap();
    assert_eq!(paths(&project), ["l0:a", "l1:a", "l3:a.b", "l4:a.b", "l2:"]);
    assert!(
        run(&mut project, into(&a, Some(&b))).is_err(),
        "inside itself"
    );
    run(&mut project, into(&b, None)).unwrap();
    assert_eq!(paths(&project), ["l0:a", "l1:a", "l3:b", "l4:b", "l2:"]);
    // Ungrouping the outer one leaves the inner one where it was.
    run(&mut project, into(&b, Some(&a))).unwrap();
    run(&mut project, VjOp::Ungroup { group: a }).unwrap();
    assert_eq!(paths(&project), ["l0:", "l1:", "l3:b", "l4:b", "l2:"]);
    // A group around it, up to the deepest there can be.
    for _ in 1..MAX_GROUP_DEPTH {
        run(&mut project, VjOp::WrapGroup { group: b.clone() }).unwrap();
    }
    assert_eq!(project.vj.depth(Some(&b)), MAX_GROUP_DEPTH);
    assert!(run(&mut project, VjOp::WrapGroup { group: b }).is_err());
    let deepest = VjOp::GroupLayers {
        layers: vec!["l3".into()],
    };
    assert!(run(&mut project, deepest).is_err());
}

#[test]
fn moving_should_stay_inside_the_group_around() {
    let (mut project, a, b) = nested();
    let step = |group: &str, up| VjOp::MoveGroup {
        group: group.into(),
        up,
    };
    run(&mut project, step(&b, true)).unwrap();
    assert_eq!(paths(&project), ["l0:", "l1:a", "l3:a", "l2:a.b", "l4:"]);
    run(&mut project, step(&b, true)).unwrap();
    assert_eq!(paths(&project)[3], "l2:a.b", "at the top of its group");
    run(&mut project, step(&a, false)).unwrap();
    assert_eq!(paths(&project), ["l1:a", "l3:a", "l2:a.b", "l0:", "l4:"]);

    // A layer dropped between two of the inner group joins it; between the outer's, the outer.
    let (mut project, ..) = nested();
    let layer = |id: &str, to| VjOp::MoveLayer {
        layer: id.into(),
        to,
    };
    run(&mut project, layer("l0", 1)).unwrap();
    assert_eq!(paths(&project), ["l1:a", "l0:a", "l2:a.b", "l3:a", "l4:"]);
    // Moved within its group, the inner one's last layer keeps it.
    run(&mut project, layer("l2", 4)).unwrap();
    assert_eq!(paths(&project), ["l1:a", "l0:a", "l3:a", "l4:", "l2:"]);
}

#[test]
fn a_file_with_groups_in_a_circle_or_apart_should_be_refused() {
    let (project, a, b) = nested();
    let mut circle = project.clone();
    circle.vj.group_mut(&a).unwrap().parent = Some(b.clone());
    assert!(circle.validate().is_err());
    let mut unknown = project.clone();
    unknown.vj.group_mut(&a).unwrap().parent = Some("nope".into());
    assert!(unknown.validate().is_err());
    let mut apart = project.clone();
    apart.vj.layers.swap(3, 4);
    assert!(apart.validate().is_err());
    // What a file says of a group in another comes back.
    let text = serde_json::to_string(&project.vj).unwrap();
    assert_eq!(serde_json::from_str::<Vj>(&text).unwrap(), project.vj);
}
