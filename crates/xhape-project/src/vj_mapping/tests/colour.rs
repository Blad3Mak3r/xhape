use super::*;
use crate::generator::Generator;

fn colour_of(project: &Project, clip: &str) -> String {
    let (_, clip) = project.vj.find_clip(clip).unwrap();
    match clip.generator.as_ref() {
        Some(Generator::Strobe { colour, .. }) => colour.clone(),
        other => panic!("not a strobe: {other:?}"),
    }
}

fn fader(owner: ColourOwner, channel: Channel) -> Target {
    Target::Colour { owner, channel }
}

fn on_clip(clip: &str) -> ColourOwner {
    ColourOwner::Generator {
        clip: clip.into(),
        name: "colour".into(),
    }
}

#[test]
fn a_colour_fader_should_move_one_channel_of_the_field() {
    let mut project = show();
    let clip = with_generator(&mut project);
    let red = fader(on_clip(&clip), Channel::Red);
    assert_eq!(red.class(), Class::Continuous);
    assert_eq!(red.range(&project.vj), Some((0.0, 1.0)));
    let op = value_op(&project.vj, &red, 0.0).unwrap();
    apply(&mut project, op).unwrap();
    project.validate().unwrap();
    assert_eq!(colour_of(&project, &clip), "#00ffff");
    let hue = fader(on_clip(&clip), Channel::Hue);
    let op = value_op(&project.vj, &hue, 0.0).unwrap();
    apply(&mut project, op).unwrap();
    assert_eq!(
        colour_of(&project, &clip),
        "#ff0000",
        "cyan turned to hue 0"
    );
}

#[test]
fn a_fader_of_a_field_that_follows_a_master_should_move_the_master() {
    let mut project = show();
    let clip = with_generator(&mut project);
    apply(
        &mut project,
        VjOp::MasterColourAdd {
            id: "m1".into(),
            name: "Brand".into(),
            colour: "#ff0000".into(),
        },
    )
    .unwrap();
    let (_, found) = project.vj.find_clip(&clip).unwrap();
    let Some(Generator::Strobe { rate, width, .. }) = found.generator.clone() else {
        panic!("a strobe");
    };
    let follow = VjOp::ClipGenerator {
        clip: clip.clone(),
        generator: Generator::Strobe {
            colour: "@master:m1".into(),
            rate,
            width,
        },
    };
    apply(&mut project, follow).unwrap();
    let green = fader(on_clip(&clip), Channel::Green);
    let op = value_op(&project.vj, &green, 1.0).unwrap();
    assert!(
        matches!(&op, VjOp::MasterColourSet { id, colour } if id == "m1" && colour == "#ffff00")
    );
    apply(&mut project, op).unwrap();
    project.validate().unwrap();
    assert_eq!(colour_of(&project, &clip), "@master:m1");
    // The master has the same faders, and a mapping of it goes when the master does.
    let master = fader(
        ColourOwner::Master {
            master: "m1".into(),
        },
        Channel::Saturation,
    );
    assert!(master.exists(&project.vj));
    apply(&mut project, VjOp::MasterColourRemove { id: "m1".into() }).unwrap();
    assert!(!master.exists(&project.vj));
    assert_eq!(colour_of(&project, &clip), "#ffff00");
}
