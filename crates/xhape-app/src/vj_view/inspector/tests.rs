use xhape_core::FrameRate;
use xhape_project::graph::{ExposedInput, Patch, PatchKind};
use xhape_project::vj::{EffectTarget, Generator, LayerMixer, ModTarget, Scope, Vj, VjOp};
use xhape_project::vj_mapping::Target;
use xhape_project::{Project, ProjectMode};

use super::*;
use crate::App;
use crate::history::Document;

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

/// Applies `op` with ids `n1`, `n2`, ... that no other call of it uses.
fn put(project: &mut Project, op: VjOp) {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(1);
    xhape_project::vj::apply(project, op, || {
        format!(
            "n{}",
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        )
    })
    .unwrap_or_else(|e| panic!("{e}"));
}

/// A show with a strobe on the first layer's first column.
fn strobe() -> (Project, String, String) {
    let mut project = show();
    let layer = project.vj.layers[0].id.clone();
    let column = project.vj.decks[0].columns[0].id.clone();
    put(
        &mut project,
        VjOp::PlaceGenerator {
            generator: serde_json::from_value(serde_json::json!({ "kind": "strobe" })).unwrap(),
            layer: layer.clone(),
            column,
        },
    );
    let clip = project.vj.layers[0].clips[0].id.clone();
    (project, layer, clip)
}

fn of(project: &Project, state: &State, focus: &Focus<'_>) -> Vec<Row> {
    rows(&project.vj, &project.videos, focus, state)
}

fn find<'a>(rows: &'a [Row], id: &str) -> &'a Row {
    rows.iter()
        .find(|row| row.id.ends_with(id))
        .unwrap_or_else(|| {
            panic!(
                "no row {id} in {:?}",
                rows.iter().map(|r| r.id.as_str()).collect::<Vec<_>>()
            )
        })
}

fn keys(rows: &[Row]) -> Vec<String> {
    rows.iter().map(|row| row.id.clone()).collect()
}

#[test]
fn nothing_selected_should_say_so_on_each_panel() {
    let project = show();
    for (tab, key) in [
        (Tab::Clip, "vj.inspector.noClip"),
        (Tab::Group, "vj.inspector.noGroup"),
    ] {
        let state = State {
            tab,
            ..State::default()
        };
        let rows = of(&project, &state, &Focus::default());
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].label, Word::key(key));
    }
}

#[test]
fn a_generator_clip_should_list_its_settings_from_its_kind() {
    let (project, _, clip) = strobe();
    let focus = Focus {
        clip: Some(&clip),
        layer: None,
    };
    let rows = of(&project, &State::default(), &focus);
    let rate = find(&rows, "/generator/rate");
    let number = rate.number(0).unwrap();
    assert_eq!(number.value, 8.0);
    assert_eq!(number.unit, "Hz");
    assert_eq!(number.text(), "8.0");
    assert!(
        number.modulation.is_some(),
        "a strobe's rate can be modulated"
    );
    // Dragging the label sideways moves the rate by pixels, a tenth of it with Shift.
    let moved = number.dragged(8.0, 40.0, false);
    assert!(moved > 8.0);
    assert!(number.dragged(8.0, 40.0, true) < moved);
    let Some(VjOp::ClipGenerator { generator, .. }) = number.at(12.0) else {
        panic!("the rate is a setting of the generator");
    };
    assert!(matches!(generator, Generator::Strobe { rate, .. } if (rate - 12.0).abs() < 1e-6));
    // A number out of its range is brought into it, and what is not a number is not an edit.
    let Some(VjOp::ClipGenerator { generator, .. }) = number.at(1e9) else {
        panic!("clamped");
    };
    assert!(matches!(generator, Generator::Strobe { rate, .. } if rate <= 30.0));
    assert!(number.at(f64::NAN).is_none());
    assert_eq!(number.typed("10"), Some(10.0));
    assert_eq!(number.typed("ten"), None);
    // The colour is a setting too.
    let Control::Colour { value, .. } = &find(&rows, "/generator/colour").control else {
        panic!("a colour");
    };
    assert_eq!(value, "#ffffff");
    assert!(matches!(
        find(&rows, "/generator/colour").text("#112233".into()),
        Some(VjOp::ClipGenerator { .. })
    ));
}

#[test]
fn a_colour_row_should_link_to_a_master_and_edit_it_while_linked() {
    let (mut project, _, clip) = strobe();
    let focus = Focus {
        clip: Some(&clip),
        layer: None,
    };
    let colour_row = |project: &xhape_project::Project| {
        let rows = of(project, &State::default(), &focus);
        find(&rows, "/generator/colour").clone()
    };
    // Not linked: a colour edits the field, and `@new` makes a master of it and follows it.
    let plain = colour_row(&project);
    let ops = plain.colour_edits("@new", "m9").unwrap();
    assert!(
        matches!(&ops[0], VjOp::MasterColourAdd { id, colour, .. } if id == "m9" && colour == "#ffffff")
    );
    assert!(
        matches!(&ops[1], VjOp::ClipGenerator { generator: Generator::Strobe { colour, .. }, .. } if colour == "@master:m9")
    );
    // Linked: a typed colour sets the master, and `@unlink` keeps its colour in the field.
    project
        .vj
        .master_colours
        .push(xhape_project::vj::MasterColour {
            id: "m9".into(),
            name: "Brand".into(),
            colour: "#102030".into(),
        });
    let Some(Generator::Strobe { colour, .. }) = project.vj.layers[0].clips[0].generator.as_mut()
    else {
        panic!("a strobe");
    };
    *colour = "@master:m9".into();
    let linked = colour_row(&project);
    let ops = linked.colour_edits("#445566", "x").unwrap();
    assert!(
        matches!(&ops[..], [VjOp::MasterColourSet { id, colour }] if id == "m9" && colour == "#445566")
    );
    let ops = linked.colour_edits("@unlink", "x").unwrap();
    assert!(
        matches!(&ops[..], [VjOp::ClipGenerator { generator: Generator::Strobe { colour, .. }, .. }] if colour == "#102030")
    );
    let ops = linked.colour_edits("@rename:Logo", "x").unwrap();
    assert!(matches!(&ops[..], [VjOp::MasterColourRename { name, .. }] if name == "Logo"));
}

#[test]
fn the_clip_panel_should_list_its_transport_and_transform() {
    let (project, _, clip) = strobe();
    let focus = Focus {
        clip: Some(&clip),
        layer: None,
    };
    let rows = of(&project, &State::default(), &focus);
    for id in [
        "/strip",
        "/duration",
        "/direction",
        "/speed",
        "/region",
        "/cues",
        "/name",
        "/trigger",
        "/playback",
        "/scale",
        "/position",
        "/rotation",
        "/anchor",
        "/crop-a",
        "/crop-b",
        "/fx",
        "/dashboard",
    ] {
        find(&rows, id);
    }
    assert!(
        !rows.iter().any(|row| row.id.ends_with("/fit")),
        "a generator has no fit"
    );
    // The trigger is picked by its place.
    let Some(VjOp::ClipTrigger { trigger, .. }) = find(&rows, "/trigger").pick(1) else {
        panic!("a trigger");
    };
    assert_eq!(trigger, xhape_project::vj::Trigger::Piano);
    assert!(matches!(
        find(&rows, "/transition").text("2".into()),
        Some(VjOp::ClipTransition { value, .. }) if value == "2"
    ));
    assert!(matches!(
        find(&rows, "/timecode").text("1:00:00:00".into()),
        Some(VjOp::ClipTimecode { value, .. }) if value == "1:00:00:00"
    ));
    let Do::SetCue { index, .. } = find(&rows, "/cues").press(2, false) else {
        panic!("an empty cue is set where the playhead is");
    };
    assert_eq!(index, 2);
}

#[test]
fn a_cue_that_is_set_should_jump_and_clear_with_alt() {
    let (mut project, _, clip) = strobe();
    put(
        &mut project,
        VjOp::ClipCue {
            clip: clip.clone(),
            index: 1,
            position: Some(0.5),
        },
    );
    let focus = Focus {
        clip: Some(&clip),
        layer: None,
    };
    let rows = of(&project, &State::default(), &focus);
    let cues = find(&rows, "/cues");
    assert!(matches!(cues.press(1, false), Do::Jump { index: 1, .. }));
    assert!(matches!(
        cues.press(1, true),
        Do::Edit(VjOp::ClipCue { position: None, .. })
    ));
}

#[test]
fn the_speed_and_the_tempo_should_edit_the_clip() {
    let (project, _, clip) = strobe();
    let focus = Focus {
        clip: Some(&clip),
        layer: None,
    };
    let rows = of(&project, &State::default(), &focus);
    let Some(VjOp::ClipSpeed { value, .. }) = find(&rows, "/speed").number(0).unwrap().at(2.0)
    else {
        panic!("a speed");
    };
    assert_eq!(value, 2.0);
    // A generator has nothing to choose, unless it came with a length in beats: that one can be left.
    assert!(!rows.iter().any(|row| row.id.ends_with("/tempo")));
    let mut project = project;
    let kept = xhape_project::vj::Tempo::Beats { beats: 4 };
    for held in project.vj.layers.iter_mut().flat_map(|l| &mut l.clips) {
        held.tempo = kept;
    }
    let rows = of(&project, &State::default(), &focus);
    let Some(VjOp::ClipTempo { tempo, .. }) = find(&rows, "/tempo").pick(1) else {
        panic!("a tempo");
    };
    assert_eq!(tempo, kept);
    let Some(VjOp::ClipTempo { tempo, .. }) = find(&rows, "/tempo").pick(0) else {
        panic!("free");
    };
    assert_eq!(tempo, xhape_project::vj::Tempo::Free);
}

#[test]
fn a_video_clip_should_set_and_detect_its_source_bpm() {
    let mut project = show();
    project.videos.push(xhape_project::VideoAsset {
        id: "v1".into(),
        name: "loop.mp4".into(),
        file: "video/loop.mp4".into(),
        link: None,
        bpm: Some(126.5),
        favorite: false,
    });
    let layer = project.vj.layers[0].id.clone();
    let column = project.vj.decks[0].columns[0].id.clone();
    put(
        &mut project,
        VjOp::PlaceVideo {
            asset: "v1".into(),
            layer,
            column,
        },
    );
    let clip = project.vj.layers[0].clips[0].id.clone();
    let focus = Focus {
        clip: Some(&clip),
        layer: None,
    };
    let rows = of(&project, &State::default(), &focus);
    let Some(VjOp::SetVideoBpm { asset, value }) = find(&rows, "/sourceBpm").text("128,5".into())
    else {
        panic!("a source bpm");
    };
    assert_eq!((asset.as_str(), value.as_str()), ("v1", "128,5"));
    let Control::Text { value, .. } = &find(&rows, "/sourceBpm").control else {
        panic!("a text box");
    };
    assert_eq!(value, "126.5");
    assert_eq!(
        find(&rows, "/sourceBpmDetect").press(0, false),
        Do::DetectBpm("v1".into())
    );
    // Free and Sync only: a video can follow the show's tempo.
    assert!(find(&rows, "/tempo").pick(2).is_none());
    assert!(matches!(
        find(&rows, "/tempo").pick(1),
        Some(VjOp::ClipTempo {
            tempo: xhape_project::vj::Tempo::Sync { .. },
            ..
        })
    ));
    // Only a file with sound that is heard has a pitch to keep.
    let heard = State {
        heard: true,
        ..State::default()
    };
    let keeps = |rows: &[Row]| rows.iter().any(|row| row.id.ends_with("/keepPitch"));
    assert!(!keeps(&rows));
    let rows = of(&project, &heard, &focus);
    let on = find(&rows, "/keepPitch").flag(true).unwrap();
    put(&mut project, on);
    assert!(project.vj.layers[0].clips[0].keep_pitch);
    let silenced = VjOp::ClipAudioRemoved {
        clip: clip.clone(),
        removed: true,
    };
    put(&mut project, silenced);
    assert!(!keeps(&of(&project, &heard, &focus)));
    // A generator has no sound to listen to.
    let (project, _, clip) = strobe();
    let focus = Focus {
        clip: Some(&clip),
        layer: None,
    };
    let rows = of(&project, &State::default(), &focus);
    assert!(!rows.iter().any(|row| row.id.ends_with("/sourceBpm")));
}

#[test]
fn effects_should_be_added_ordered_and_bypassed_from_the_catalogue() {
    let (mut project, layer, _) = strobe();
    let state = State {
        tab: Tab::Layer,
        ..State::default()
    };
    let focus = Focus {
        clip: None,
        layer: Some(&layer),
    };
    let rows = of(&project, &state, &focus);
    let add = find(&rows, "/add");
    let Control::Select {
        options, current, ..
    } = &add.control
    else {
        panic!("a select");
    };
    // The select that adds has no option chosen, so the screen shows its words in the box.
    assert_eq!(*current, None);
    assert_eq!(add.label, Word::key("vj.effect.add"));
    // The kind of the layer is a fact beside its label, not a note with no label.
    assert!(matches!(
        &find(&rows, "/kind").control,
        Control::Value(Word::Key(key)) if key == "vj.layer.kindDeck"
    ));
    assert_eq!(find(&rows, "/kind").label, Word::key("vj.layer.kind"));
    // The kinds are listed by category, each under its heading, and none is for the composition only.
    assert!(options[0].heading);
    assert!(
        !options
            .iter()
            .any(|o| o.word == Word::key("vj.effect.feedback"))
    );
    let brightness = options
        .iter()
        .position(|o| o.word == Word::key("vj.effect.brightness"))
        .unwrap();
    assert!(!options[brightness].heading);
    let Some(op) = add.pick(brightness) else {
        panic!("a pick adds an effect");
    };
    put(&mut project, op);
    assert_eq!(add.pick(0), None, "a heading adds nothing");
    put(
        &mut project,
        VjOp::AddEffect {
            target: xhape_project::vj::EffectTarget::Layer(layer.clone()),
            kind: "blur".into(),
        },
    );
    let rows = of(&project, &state, &focus);
    let first = project.vj.layers[0].effects[0].id.clone();
    // Section headers also fold; count only the heads of the actual effects.
    let heads = rows
        .iter()
        .filter(|row| {
            matches!(&row.control, Control::Head(head)
                if head.fold.as_ref().is_some_and(|(id, _)| id == &row.id))
        })
        .count();
    assert_eq!(heads, 2);
    let head = find(&rows, &first);
    // Move up is not possible on the first, bypass is an edit, and the name folds the effect.
    assert_eq!(head.press(5, false), Do::Nothing, "the first cannot go up");
    assert!(matches!(
        head.press(6, false),
        Do::Edit(VjOp::MoveEffect { index: 1, .. })
    ));
    assert!(matches!(
        head.press(0, false),
        Do::Edit(VjOp::EffectBypass { bypass: true, .. })
    ));
    assert!(matches!(head.fold(), Do::Fold(_)));
    // The preset key offers the presets of its own kind of effect, and can always save.
    let Do::Presets(menu) = head.press(2, false) else {
        panic!("the preset key opens a menu");
    };
    assert_eq!(
        menu.target,
        crate::vj_view::presets::Target::Effect(first.clone())
    );
    assert_eq!(menu.only.as_deref(), Some("brightness"));
    assert!(menu.can_save);
    // The stack's own key offers every preset, and saves what it holds.
    let Do::Presets(stack) = find(&rows, "/fx").press(0, false) else {
        panic!("the stack has a preset key");
    };
    assert_eq!((stack.only, stack.can_save), (None, true));
    // Its settings follow it, each from the catalogue.
    let amount = find(&rows, &format!("{first}/amount")).number(0).unwrap();
    assert_eq!((amount.min, amount.max, amount.value), (-1.0, 1.0, 0.0));
    let Some(VjOp::EffectParams { kind, .. }) = amount.at(0.5) else {
        panic!("a setting of the effect");
    };
    assert_eq!(
        serde_json::to_value(kind).unwrap()["amount"],
        serde_json::json!(0.5)
    );
    // Folded, the settings are gone.
    let mut folded = state.clone();
    assert!(folded.apply(&Do::Fold(first.clone())));
    let rows = of(&project, &folded, &focus);
    assert!(!rows.iter().any(|row| row.id == format!("{first}/amount")));
    // Opened again, they are back.
    folded.apply(&Do::Fold(first.clone()));
    assert!(
        of(&project, &folded, &focus)
            .iter()
            .any(|row| row.id == format!("{first}/amount"))
    );
}

#[test]
fn a_lut_effect_should_choose_among_the_tables_of_the_show_and_load_one() {
    let (mut project, layer, _) = strobe();
    put(
        &mut project,
        VjOp::AddEffect {
            target: xhape_project::vj::EffectTarget::Layer(layer.clone()),
            kind: "lut".into(),
        },
    );
    let id = project.vj.layers[0].effects[0].id.clone();
    let state = State {
        tab: Tab::Layer,
        ..State::default()
    };
    let focus = Focus {
        clip: None,
        layer: Some(&layer),
    };
    let chosen = |project: &Project| {
        let rows = of(project, &state, &focus);
        let row = rows.iter().find(|row| row.id == format!("{id}/lut"));
        let Control::Select {
            options, current, ..
        } = &row.expect("the choice of a table").control
        else {
            panic!("not a select");
        };
        (options.len(), options[current.unwrap()].word.clone())
    };
    assert_eq!(chosen(&project), (1, Word::raw("—")));
    let rows = of(&project, &state, &focus);
    let load = rows.iter().find(|row| row.id == format!("{id}/load"));
    let Control::Buttons(buttons) = &load.expect("the button that loads one").control else {
        panic!("not a button");
    };
    assert_eq!(buttons[0].act, Do::LoadLut(id.clone()));
    let text = "LUT_1D_SIZE 2\n0 0 0\n1 1 1\n";
    let op = VjOp::EffectLut {
        effect: id.clone(),
        lut: xhape_project::lut::Lut::parse("Warm", text).unwrap(),
    };
    put(&mut project, op);
    assert_eq!(chosen(&project), (1, Word::raw("Warm")));
    // One tried after another takes its place in the list.
    let text = "LUT_1D_SIZE 2\n1 1 1\n0 0 0\n";
    let op = VjOp::EffectLut {
        effect: id.clone(),
        lut: xhape_project::lut::Lut::parse("Negative", text).unwrap(),
    };
    put(&mut project, op);
    assert_eq!(chosen(&project), (1, Word::raw("Negative")));
    // The library comes after the tables of the show, and picking there reads the file first.
    let file = |folder: &str, name: &str| crate::luts::LutFile {
        folder: folder.into(),
        name: name.into(),
        path: name.into(),
    };
    let with_library = State {
        luts: vec![file("", "Mine"), file("Films", "Old")],
        ..state.clone()
    };
    let rows = of(&project, &with_library, &focus);
    let row = find(&rows, "/lut");
    let Control::Select { options, .. } = &row.control else {
        panic!("not a select");
    };
    let headings: Vec<_> = options.iter().map(|option| option.heading).collect();
    assert_eq!(headings, [false, true, false, true, false]);
    assert_eq!(options[1].word, Word::key("vj.lut.library"));
    assert_eq!(row.choose(3), Do::Nothing);
    let path = "Old".into();
    assert_eq!(
        row.choose(4),
        Do::UseLut {
            effect: id.clone(),
            path
        }
    );
    // A preset from another show can name one this show does not have.
    project.vj.graphs.luts.clear();
    assert_eq!(chosen(&project), (1, Word::key("vj.lut.missing")));
}

#[test]
fn an_effect_should_show_only_the_pace_that_applies() {
    let (mut project, layer, _) = strobe();
    put(
        &mut project,
        VjOp::AddEffect {
            target: xhape_project::vj::EffectTarget::Layer(layer.clone()),
            kind: "rotate".into(),
        },
    );
    let id = project.vj.layers[0].effects[0].id.clone();
    let state = State {
        tab: Tab::Layer,
        ..State::default()
    };
    let focus = Focus {
        clip: None,
        layer: Some(&layer),
    };
    let ids = keys(&of(&project, &state, &focus));
    let synced = ids.contains(&format!("{id}/beats"));
    assert_ne!(
        synced,
        ids.contains(&format!("{id}/rate")),
        "one of the two"
    );
}

#[test]
fn a_pair_of_numbers_that_belong_together_should_share_a_row() {
    let (mut project, layer, _) = strobe();
    put(
        &mut project,
        VjOp::AddEffect {
            target: xhape_project::vj::EffectTarget::Layer(layer.clone()),
            kind: "shift".into(),
        },
    );
    let id = project.vj.layers[0].effects[0].id.clone();
    let state = State {
        tab: Tab::Layer,
        ..State::default()
    };
    let focus = Focus {
        clip: None,
        layer: Some(&layer),
    };
    let rows = of(&project, &state, &focus);
    let pair = find(&rows, &format!("{id}/x"));
    assert!(pair.number(1).is_some());
    assert!(!rows.iter().any(|row| row.id == format!("{id}/y")));
}

#[test]
fn a_modulation_should_start_open_and_edit_its_source() {
    let (project, layer, _) = strobe();
    let mut state = State {
        tab: Tab::Layer,
        ..State::default()
    };
    let focus = Focus {
        clip: None,
        layer: Some(&layer),
    };
    let rows = of(&project, &state, &focus);
    let master = find(&rows, "/master").number(0).unwrap();
    let modulation = master
        .modulation
        .as_ref()
        .expect("a layer's master can be modulated");
    assert!(!modulation.on);
    let Do::Start(key, op) = modulation.press() else {
        panic!("it starts a modulation");
    };
    assert!(matches!(
        op,
        VjOp::SetModulation {
            modulation: Some(_),
            ..
        }
    ));
    let mut project = project;
    put(&mut project, op);
    assert!(state.apply(&Do::Start(key, VjOp::CompositionBypass { bypass: false })));
    let rows = of(&project, &state, &focus);
    // Its rows come under the master, deeper.
    let source = rows
        .iter()
        .find(|row| row.id.ends_with("/source") && row.depth == 1)
        .expect("the source of the modulation");
    // LFO, audio, off: audio is the one to go to.
    let Some(VjOp::SetModulation {
        modulation: Some(audio),
        ..
    }) = source.pick(1)
    else {
        panic!("a source");
    };
    assert!(matches!(
        audio.source,
        xhape_project::vj_modulation::Source::Audio { .. }
    ));
    assert!(matches!(
        source.pick(3),
        Some(VjOp::SetModulation {
            modulation: None,
            ..
        })
    ));
    let Some(VjOp::SetModulation {
        modulation: Some(envelope),
        ..
    }) = source.pick(2)
    else {
        panic!("an envelope");
    };
    assert!(matches!(
        envelope.source,
        xhape_project::vj_modulation::Source::Envelope(_)
    ));
    assert_eq!(source.pick(0), None, "it is the LFO already");
    // The curve of an envelope is drawn, and what is done to it is an edit of its points.
    let mut enveloped = project.clone();
    put(&mut enveloped, source.pick(2).unwrap());
    let drawn = of(&enveloped, &state, &focus);
    let edited = find(&drawn, "/curve").curve(|curve| curve.moved(1, [0.4, 0.8]));
    let Some(VjOp::SetModulation {
        modulation: Some(edited),
        ..
    }) = edited
    else {
        panic!("an edit of the curve");
    };
    let xhape_project::vj_modulation::Source::Envelope(edited) = edited.source else {
        panic!("an envelope");
    };
    assert_eq!(edited.points.points()[1], [0.4, 0.8]);
    assert_eq!(source.curve(|curve| Some(*curve)), None, "no curve there");
    // The limits are numbers of the setting, in its own units.
    let between = rows
        .iter()
        .find(|row| row.id.ends_with("/between"))
        .unwrap();
    assert_eq!(between.number(0).unwrap().shown, 100.0);
    assert!(between.number(1).is_some());
    // Pressing the button again closes the rows, now that it is modulated.
    let rows_now = of(&project, &state, &focus);
    let again = find(&rows_now, "/master")
        .number(0)
        .unwrap()
        .modulation
        .as_ref()
        .unwrap()
        .press();
    assert!(matches!(again, Do::Open(_)));
}

#[test]
fn the_fader_of_a_duration_should_give_short_times_most_of_its_run() {
    let (project, layer, clip) = strobe();
    let focus = Focus {
        clip: Some(&clip),
        layer: Some(&layer),
    };
    let rows = of(&project, &State::default(), &focus);
    let duration = find(&rows, "/duration").number(0).unwrap();
    assert!((0.4..0.5).contains(&duration.fraction()));
    assert!((duration.along(duration.fraction()) - duration.value).abs() < 1e-6);
    assert!((duration.along(0.0) - 0.1).abs() < 1e-6);
    assert!((duration.along(1.0) - 3600.0).abs() < 1e-6);
}

#[test]
fn the_levels_of_a_layer_should_edit_it_by_their_ranges() {
    let (project, layer, _) = strobe();
    let state = State {
        tab: Tab::Layer,
        ..State::default()
    };
    let focus = Focus {
        clip: None,
        layer: Some(&layer),
    };
    let rows = of(&project, &state, &focus);
    let opacity = find(&rows, "/opacity").number(0).unwrap();
    assert_eq!(opacity.text(), "100");
    assert_eq!(opacity.along(0.25), 0.25);
    assert_eq!(opacity.fraction(), 1.0);
    assert!(matches!(
        opacity.at(0.4),
        Some(VjOp::LayerOpacity { value, .. }) if (value - 0.4).abs() < 1e-6
    ));
    assert!(matches!(
        find(&rows, "/blend").pick(1),
        Some(VjOp::LayerBlend { .. })
    ));
    assert!(matches!(
        find(&rows, "/autopilot").pick(3),
        Some(VjOp::LayerAutopilot { .. })
    ));
    assert!(matches!(
        find(&rows, "/routeOnly").flag(true),
        Some(VjOp::LayerRouteOnly { enabled: true, .. })
    ));
    assert!(matches!(
        find(&rows, "/source").pick(0),
        Some(VjOp::LayerSource { source: None, .. })
    ));
    assert!(matches!(
        find(&rows, "/mask").pick(1),
        Some(VjOp::LayerMask { mask: Some(_), .. })
    ));
    // What of the mask counts is asked once there is one.
    assert!(!rows.iter().any(|row| row.id.ends_with("/maskBy")));
    let mut masked = project.clone();
    let edit = find(&rows, "/mask").pick(1).unwrap();
    put(&mut masked, edit);
    assert!(matches!(
        find(&of(&masked, &state, &focus), "/maskBy").pick(1),
        Some(VjOp::LayerMaskBy {
            by: xhape_project::vj::MaskBy::Shape,
            ..
        })
    ));
}

#[test]
fn a_clip_selected_should_show_its_layer_in_the_layer_panel() {
    let (project, layer, clip) = strobe();
    let state = State {
        tab: Tab::Layer,
        ..State::default()
    };
    let rows = of(
        &project,
        &state,
        &Focus {
            clip: Some(&clip),
            layer: None,
        },
    );
    assert!(rows.iter().any(|row| row.id == format!("{layer}/name")));
}

#[test]
fn a_group_should_list_its_blend_levels_and_effects() {
    let mut project = show();
    let layers: Vec<String> = project
        .vj
        .layers
        .iter()
        .take(2)
        .map(|l| l.id.clone())
        .collect();
    put(&mut project, VjOp::GroupLayers { layers });
    let group = project.vj.groups[0].id.clone();
    let state = State {
        tab: Tab::Group,
        group: Some(group.clone()),
        ..State::default()
    };
    let rows = of(&project, &state, &Focus::default());
    for id in [
        "/name", "/blend", "/master", "/opacity", "/note", "/fx", "/add",
    ] {
        find(&rows, id);
    }
    assert!(matches!(
        find(&rows, "/master").number(0).unwrap().at(0.5),
        Some(VjOp::GroupMaster { .. })
    ));
    assert!(matches!(
        find(&rows, "/blend").pick(1),
        Some(VjOp::GroupBlend { .. })
    ));
}

#[test]
fn the_composition_should_take_the_effects_that_need_its_frames() {
    let project = show();
    let state = State {
        tab: Tab::Composition,
        ..State::default()
    };
    let rows = of(&project, &state, &Focus::default());
    let Control::Select { options, .. } = &find(&rows, "/add").control else {
        panic!("a select");
    };
    assert!(
        options
            .iter()
            .any(|o| o.word == Word::key("vj.effect.feedback"))
    );
    assert!(matches!(
        find(&rows, "composition/bypass").flag(true),
        Some(VjOp::CompositionBypass { bypass: true })
    ));
}

#[test]
fn the_dashboard_should_list_eight_knobs_and_the_one_picked() {
    let project = show();
    let mut state = State {
        tab: Tab::Dashboard,
        ..State::default()
    };
    let rows = of(&project, &state, &Focus::default());
    for at in 0..8 {
        let knob = find(&rows, &format!("/knob/{at}")).number(0).unwrap();
        assert!(matches!(
            knob.at(0.5),
            Some(VjOp::DashboardValue { knob, .. }) if knob == at
        ));
    }
    // Picking a knob shows its name, and the first has none that moves anything.
    assert_eq!(
        find(&rows, "/pick").press(3, false),
        Do::Knob(Scope::Composition, 3)
    );
    // The eight keys are the row, so it is not labelled like the name field below them.
    assert_eq!(find(&rows, "/pick").label, Word::raw(""));
    assert!(state.apply(&Do::Knob(Scope::Composition, 3)));
    let rows = of(&project, &state, &Focus::default());
    assert!(matches!(
        find(&rows, "/name/3").text("Strobe".into()),
        Some(VjOp::RenameKnob { knob: 3, .. })
    ));
    find(&rows, "/links/3");
}

#[test]
fn the_links_of_a_knob_should_be_unlinked_and_limited() {
    let (mut project, layer, _) = strobe();
    put(
        &mut project,
        VjOp::DashboardLink {
            scope: xhape_project::vj::Scope::Composition,
            knob: 0,
            target: xhape_project::vj::Target::LayerMaster { layer },
            min: None,
            max: None,
        },
    );
    let state = State {
        tab: Tab::Dashboard,
        ..State::default()
    };
    let rows = of(&project, &state, &Focus::default());
    let link = find(&rows, "/link/0/0");
    // The row names the number by where it is and what of it.
    assert_eq!(
        link.label
            .text(&|k| k.to_owned(), &|k, v| format!("{k}({v})")),
        "vj.layer.default(1) · vj.map.target.layerMaster"
    );
    assert!(matches!(
        link.press(0, false),
        Do::Edit(VjOp::DashboardUnlink { .. })
    ));
    let range = find(&rows, "/link/0/0/range");
    assert!(matches!(
        range.number(1).unwrap().at(0.5),
        Some(VjOp::DashboardLink { max: Some(max), .. }) if (max - 0.5).abs() < 1e-6
    ));
}

#[test]
fn a_whole_number_should_be_rounded_to_a_whole() {
    let (mut project, layer, _) = strobe();
    put(
        &mut project,
        VjOp::AddEffect {
            target: xhape_project::vj::EffectTarget::Layer(layer.clone()),
            kind: "kaleidoscope".into(),
        },
    );
    let id = project.vj.layers[0].effects[0].id.clone();
    let state = State {
        tab: Tab::Layer,
        ..State::default()
    };
    let focus = Focus {
        clip: None,
        layer: Some(&layer),
    };
    let rows = of(&project, &state, &focus);
    let segments = find(&rows, &format!("{id}/segments")).number(0).unwrap();
    assert!(segments.whole);
    let Some(VjOp::EffectParams { kind, .. }) = segments.at(7.4) else {
        panic!("segments");
    };
    assert_eq!(
        serde_json::to_value(kind).unwrap()["segments"].as_f64(),
        Some(7.0)
    );
}

#[test]
fn every_row_should_have_its_own_id() {
    let (mut project, layer, clip) = strobe();
    for kind in ["brightness", "blur", "kaleidoscope", "shift"] {
        for target in [
            xhape_project::vj::EffectTarget::Clip(clip.clone()),
            xhape_project::vj::EffectTarget::Layer(layer.clone()),
        ] {
            put(
                &mut project,
                VjOp::AddEffect {
                    target,
                    kind: kind.into(),
                },
            );
        }
    }
    let mut state = State::default();
    for tab in [Tab::Clip, Tab::Layer, Tab::Composition, Tab::Dashboard] {
        state.tab = tab;
        let focus = Focus {
            clip: Some(&clip),
            layer: Some(&layer),
        };
        let ids = keys(&of(&project, &state, &focus));
        let unique: std::collections::HashSet<_> = ids.iter().collect();
        assert_eq!(unique.len(), ids.len(), "{tab:?}: {ids:?}");
    }
}

#[test]
fn a_hand_move_should_reach_the_backend_without_a_step_of_undo_each() {
    let scratch = tempfile::tempdir().unwrap();
    let app = App::new(crate::Paths {
        data: scratch.path().join("data"),
        logs: scratch.path().join("logs"),
        cache: scratch.path().join("cache"),
    });
    let state = app
        .project_new("Show".into(), FrameRate::Fps25, Some(ProjectMode::Vj))
        .unwrap();
    let mut document = Document::new(state.project.clone());
    let layer = state.project.vj.layers[0].id.clone();
    let level = |document: &Document| document.project().vj.layers[0].opacity;
    let op = |value: f32| VjOp::LayerOpacity {
        layer: layer.clone(),
        value,
    };
    assert!(drag(&app, &mut document, op(0.8)).unwrap());
    assert!(drag(&app, &mut document, op(0.6)).unwrap());
    assert_eq!(level(&document), 0.6);
    assert!(!document.can_undo(), "a move is no step yet");
    commit(&app, &mut document, op(0.4), true).unwrap();
    assert_eq!(level(&document), 0.4);
    document.undo();
    assert_eq!(level(&document), 1.0, "the whole sweep is one step");
    assert!(!document.can_undo());
    // An edit that is not a number cannot be previewed, and is left for the commit.
    assert!(
        !drag(
            &app,
            &mut document,
            VjOp::RenameLayer {
                layer: layer.clone(),
                name: "x".into()
            }
        )
        .unwrap()
    );
    commit(
        &app,
        &mut document,
        VjOp::RenameLayer {
            layer,
            name: "x".into(),
        },
        false,
    )
    .unwrap();
    assert!(document.can_undo());
}

#[test]
fn words_should_ask_the_first_key_that_has_words() {
    let say = |key: &str| {
        if key == "b" {
            "Bee".to_owned()
        } else {
            key.to_owned()
        }
    };
    let with = |key: &str, value: &str| format!("{key}:{value}");
    let first = Word::first(&["a".into(), "b".into()], "raw");
    assert_eq!(first.text(&say, &with), "Bee");
    assert_eq!(Word::first(&["a".into()], "raw").text(&say, &with), "raw");
    assert_eq!(Word::with("k", 3).text(&say, &with), "k:3");
    assert_eq!(first.keys(), vec!["a", "b"]);
    let joined = Word::join(
        vec![Word::key("b"), Word::raw("x"), Word::with("k", 3)],
        " · ",
    );
    assert_eq!(joined.text(&say, &with), "Bee · x · k:3");
    assert_eq!(joined.keys(), vec!["b", "k"]);
}

#[test]
fn a_built_in_graph_effect_should_be_added_and_named_not_missing() {
    use super::super::library::{Dragged, effect_op};
    use xhape_project::vj::EffectTarget;
    let (mut project, layer, clip) = strobe();
    let op = effect_op(
        &Dragged::GraphEffect("builtin/soft-glow".into()),
        &EffectTarget::Clip(clip.clone()),
    )
    .expect("a graph effect goes on a clip");
    put(&mut project, op);
    let focus = Focus {
        clip: Some(&clip),
        layer: Some(&layer),
    };
    let state = State {
        tab: Tab::Clip,
        ..State::default()
    };
    let rows = of(&project, &state, &focus);
    let effect = project.vj.layers[0].clips[0].effects[0].id.clone();
    let head = find(&rows, &effect);
    assert_eq!(head.label, Word::key("vj.graphEffect.softGlow"));
    assert_ne!(head.label, Word::key("vj.effect.graphMissing"));
}

#[test]
fn a_knob_should_have_a_key_that_links_it_and_shows_when_it_does() {
    let project = show();
    let mut state = State {
        tab: Tab::Dashboard,
        ..State::default()
    };
    let rows = of(&project, &state, &Focus::default());
    let key = find(&rows, "/link-key/0");
    assert_eq!(key.press(0, false), Do::Link(Scope::Composition, 0));
    let Control::Buttons(buttons) = &key.control else {
        panic!("a key");
    };
    assert!(!buttons[0].on);
    assert_eq!(buttons[0].label, Word::key("vj.dashboard.link"));
    state.linking = Some((Scope::Composition, 0));
    let rows = of(&project, &state, &Focus::default());
    let Control::Buttons(buttons) = &find(&rows, "/link-key/0").control else {
        panic!("a key");
    };
    assert!(buttons[0].on);
    assert_eq!(buttons[0].label, Word::key("vj.dashboard.linking"));
}

#[test]
fn the_controls_that_can_be_mapped_should_name_their_target() {
    let (mut project, layer, clip) = strobe();
    put(
        &mut project,
        VjOp::AddEffect {
            target: xhape_project::vj::EffectTarget::Layer(layer.clone()),
            kind: "kaleidoscope".into(),
        },
    );
    let effect = project.vj.layers[0].effects[0].id.clone();
    let focus = Focus {
        clip: Some(&clip),
        layer: Some(&layer),
    };
    // A generator number, and the speed of the clip.
    let state = State {
        tab: Tab::Clip,
        ..State::default()
    };
    let rows = of(&project, &state, &focus);
    assert_eq!(
        find(&rows, &format!("{clip}/generator/rate"))
            .number(0)
            .unwrap()
            .map,
        Some(Target::GeneratorNumber {
            clip: clip.clone(),
            name: "rate".into()
        })
    );
    assert_eq!(
        find(&rows, &format!("{clip}/speed")).number(0).unwrap().map,
        Some(Target::ClipSpeed { clip: clip.clone() })
    );
    // The bypass of an effect and its numbers, and the autopilot of the layer.
    let state = State {
        tab: Tab::Layer,
        ..State::default()
    };
    let rows = of(&project, &state, &focus);
    let Control::Head(head) = &find(&rows, &effect).control else {
        panic!("a head");
    };
    assert_eq!(
        head.buttons[0].map,
        Some(Target::EffectBypass {
            effect: effect.clone()
        })
    );
    assert_eq!(
        find(&rows, &format!("{effect}/segments"))
            .number(0)
            .unwrap()
            .map,
        Some(Target::EffectParam {
            effect,
            param: "segments".into()
        })
    );
    assert_eq!(
        find(&rows, &format!("{layer}/autopilot")).map,
        Some(Target::LayerAutopilot { layer })
    );
    // The knobs of the dashboard.
    let state = State {
        tab: Tab::Dashboard,
        ..State::default()
    };
    let rows = of(&project, &state, &Focus::default());
    assert_eq!(
        find(&rows, "/knob/2").number(0).unwrap().map,
        Some(Target::Dashboard { knob: 2 })
    );
}

#[test]
fn text_block_should_keep_lines_and_offer_fonts_and_styles() {
    let (mut project, _, clip) = strobe();
    let generator = serde_json::from_value(serde_json::json!({
        "kind": "text",
        "text": "first\nsecond",
        "font": "Unavailable Xhape test family",
        "style": "Regular"
    }))
    .unwrap();
    put(
        &mut project,
        VjOp::ClipGenerator {
            clip: clip.clone(),
            generator,
        },
    );
    let focus = Focus {
        clip: Some(&clip),
        layer: None,
    };
    let rows = of(&project, &State::default(), &focus);
    let Some(VjOp::ClipGenerator { generator, .. }) =
        find(&rows, "/generator/text").text("one\ntwo".into())
    else {
        panic!("text editing should retain line breaks");
    };
    assert!(matches!(generator, Generator::Text { text, .. } if text == "one\ntwo"));
    let font = find(&rows, "/generator/font");
    let Control::Select {
        options, current, ..
    } = &font.control
    else {
        panic!("font should be a select");
    };
    assert_eq!(
        options[current.unwrap()].word,
        Word::raw("Unavailable Xhape test family")
    );
    let inter = options
        .iter()
        .position(|option| option.word == Word::raw("Inter"))
        .unwrap();
    let Some(VjOp::ClipGenerator { generator, .. }) = font.pick(inter) else {
        panic!("selecting a family should edit the generator");
    };
    assert!(matches!(generator, Generator::Text { font, .. } if font == "Inter"));
    assert!(matches!(
        find(&rows, "/generator/style").control,
        Control::Select { .. }
    ));
}

#[test]
fn a_countdown_should_offer_its_time_and_not_what_would_change_it() {
    let (mut project, _, clip) = strobe();
    let generator = serde_json::from_str(r#"{"kind":"countdown"}"#).unwrap();
    put(
        &mut project,
        VjOp::ClipGenerator {
            clip: clip.clone(),
            generator,
        },
    );
    let focus = Focus {
        clip: Some(&clip),
        layer: None,
    };
    let rows = of(&project, &State::default(), &focus);
    for fixed in ["duration", "speed", "tempo", "region"] {
        assert!(!rows.iter().any(|row| row.id == format!("{clip}/{fixed}")));
    }
    let options = |id: &str| match &find(&rows, id).control {
        Control::Segments { options, .. } => options.len(),
        _ => panic!("{id} should be segments"),
    };
    assert_eq!((options("/direction"), options("/playback")), (2, 3));
    let Some(op) = find(&rows, "/generator/time").text("10:00".into()) else {
        panic!("the time should edit the clip");
    };
    put(&mut project, op);
    let (_, found) = project.vj.find_clip(&clip).unwrap();
    assert_eq!(found.duration, 600.0);
}

#[test]
fn a_clock_should_have_no_transport_and_a_format_only_for_the_time_of_day() {
    let (mut project, _, clip) = strobe();
    let mut ids = |json: &str| {
        put(
            &mut project,
            VjOp::ClipGenerator {
                clip: clip.clone(),
                generator: serde_json::from_str(json).unwrap(),
            },
        );
        let focus = Focus {
            clip: Some(&clip),
            layer: None,
        };
        let rows = of(&project, &State::default(), &focus);
        [
            "transport",
            "playback",
            "fit",
            "generator/hours12",
            "generator/seconds",
        ]
        .map(|id| rows.iter().any(|row| row.id == format!("{clip}/{id}")))
    };
    assert_eq!(
        ids(r#"{"kind":"clock"}"#),
        [false, false, false, true, true]
    );
    assert_eq!(ids(r#"{"kind":"clock","shows":"timecode"}"#), [false; 5]);
}

#[test]
fn an_animated_text_should_only_have_the_settings_its_animations_use() {
    let (mut project, _, clip) = strobe();
    let mut has = |enter: &str, motion: &str, exit: &str| {
        put(
            &mut project,
            VjOp::ClipGenerator {
                clip: clip.clone(),
                generator: serde_json::from_value(serde_json::json!({
                    "kind": "animatedText", "enter": enter, "motion": motion, "exit": exit
                }))
                .unwrap(),
            },
        );
        let focus = Focus {
            clip: Some(&clip),
            layer: None,
        };
        let rows = of(&project, &State::default(), &focus);
        assert!(matches!(
            &find(&rows, "/playback").control,
            Control::Segments { options, .. } if options.len() == 4
        ));
        ["by", "order", "transition", "stagger", "cycle", "amount"].map(|key| {
            rows.iter()
                .any(|row| row.id == format!("{clip}/generator/{key}"))
        })
    };
    assert_eq!(has("none", "none", "none"), [false; 6]);
    assert_eq!(has("none", "scrollLeft", "none"), [false; 6]);
    assert_eq!(
        has("up", "none", "none"),
        [true, true, true, true, false, false]
    );
    assert_eq!(
        has("none", "wave", "none"),
        [true, false, false, false, true, true]
    );
    assert_eq!(has("none", "wave", "pop"), [true; 6]);
}

#[test]
fn inspector_sections_should_fold_independently_without_editing_the_show() {
    let (project, layer, clip) = strobe();
    let focus = Focus {
        clip: Some(&clip),
        layer: Some(&layer),
    };
    for tab in [Tab::Clip, Tab::Layer] {
        let mut state = State {
            tab,
            ..State::default()
        };
        let open = of(&project, &state, &focus);
        let properties = find(&open, "/properties").fold();
        let transform = find(&open, "/transform").fold();
        assert!(state.apply(&properties));
        let folded = of(&project, &state, &focus);
        assert!(folded.len() < open.len());
        assert!(!folded.iter().any(|row| row.id.ends_with("/name")));
        find(&folded, "/scale");
        assert!(state.apply(&transform));
        let folded = of(&project, &state, &focus);
        assert!(!folded.iter().any(|row| row.id.ends_with("/scale")));
        find(&folded, "/fx");
        assert!(state.apply(&properties));
        let folded = of(&project, &state, &focus);
        find(&folded, "/name");
        assert!(!folded.iter().any(|row| row.id.ends_with("/scale")));
        assert!(state.apply(&transform));
        assert_eq!(keys(&of(&project, &state, &focus)), keys(&open));
    }
}

#[test]
fn reverse_or_fast_play_of_a_forward_only_video_should_carry_a_warning() {
    let (mut project, _, clip) = strobe();
    let asset = project
        .vj
        .find_clip(&clip)
        .expect("the clip")
        .1
        .asset
        .clone();
    let focus = Focus {
        clip: Some(&clip),
        layer: None,
    };
    let mut state = State::default();
    state.heavy.insert(asset);
    let has = |project: &Project| {
        of(project, &state, &focus)
            .iter()
            .any(|r| r.id.ends_with("/heavy"))
    };
    assert!(!has(&project), "forward at normal speed is light");
    put(
        &mut project,
        VjOp::ClipDirection {
            clip: clip.clone(),
            direction: xhape_project::vj::Direction::Reverse,
        },
    );
    assert!(has(&project));
    assert!(
        !of(&project, &State::default(), &focus)
            .iter()
            .any(|r| r.id.ends_with("/heavy")),
        "a video that decodes freely has no warning"
    );
}

#[test]
fn a_new_master_made_from_an_effect_colour_should_be_a_valid_project() {
    let (mut project, _, clip) = strobe();
    put(
        &mut project,
        VjOp::AddEffect {
            target: xhape_project::vj::EffectTarget::Clip(clip.clone()),
            kind: "tint".into(),
        },
    );
    let focus = Focus {
        clip: Some(&clip),
        layer: None,
    };
    let rows = of(&project, &State::default(), &focus);
    let row = rows
        .iter()
        .find(|row| row.id.ends_with("/colour") && !row.id.contains("generator"))
        .expect("the tint's colour");
    let ops = row.colour_edits("@new", "m1").unwrap();
    assert_eq!(ops.len(), 2, "{ops:?}");
    for op in ops {
        put(&mut project, op);
        project.validate().unwrap_or_else(|e| panic!("{e}"));
    }
    assert_eq!(project.vj.master_colours.len(), 1);
}

#[test]
fn the_composition_panel_should_list_the_master_colours_and_add_one() {
    let mut project = show();
    let state = State {
        tab: Tab::Composition,
        ..State::default()
    };
    let rows = of(&project, &state, &Focus::default());
    let Control::Buttons(buttons) = &find(&rows, "masters/new").control else {
        panic!("a button");
    };
    let Do::Edit(op) = buttons[0].act.clone() else {
        panic!("it adds a master");
    };
    put(&mut project, op);
    project.validate().unwrap();
    let rows = of(&project, &state, &Focus::default());
    let Control::Colour {
        value, can_link, ..
    } = &find(&rows, "/colour").control
    else {
        panic!("the colour of the master");
    };
    assert_eq!(value, "#ffffff");
    assert!(!can_link, "a master does not follow another");
    let ops = find(&rows, "/colour").colour_edits("#102030", "x").unwrap();
    assert!(matches!(&ops[..], [VjOp::MasterColourSet { colour, .. }] if colour == "#102030"));
    // A second one takes the next free id.
    let Control::Buttons(buttons) = &find(&rows, "masters/new").control else {
        panic!("a button");
    };
    assert!(matches!(&buttons[0].act, Do::Edit(VjOp::MasterColourAdd { id, .. }) if id == "m2"));
}

#[test]
fn a_master_colour_should_open_six_faders_a_mapping_can_drive() {
    let mut project = show();
    put(
        &mut project,
        VjOp::MasterColourAdd {
            id: "m1".into(),
            name: "Wash".into(),
            colour: "#ff0000".into(),
        },
    );
    let mut state = State {
        tab: Tab::Composition,
        ..State::default()
    };
    let key = "masters/m1/colour/palette";
    let closed = of(&project, &state, &Focus::default());
    assert!(!closed.iter().any(|row| row.id == key));
    assert!(!closed.iter().any(|row| row.id.contains("/fader/")));
    state.open.insert(key.into());
    let rows = of(&project, &state, &Focus::default());
    let targets: Vec<_> = rows
        .iter()
        .filter(|row| row.id.starts_with("masters/m1/colour/fader/"))
        .filter_map(|row| match &row.control {
            Control::Numbers(numbers) => numbers[0].map.clone(),
            _ => None,
        })
        .collect();
    assert_eq!(targets.len(), 6);
    assert!(targets.iter().all(|t| matches!(
        t,
        Target::Colour { owner: xhape_project::vj_mapping::ColourOwner::Master { master }, .. }
            if master == "m1"
    )));
}

#[test]
fn a_colour_that_follows_a_master_should_say_to_map_the_master() {
    let (mut project, _, clip) = strobe();
    put(
        &mut project,
        VjOp::AddEffect {
            target: xhape_project::vj::EffectTarget::Clip(clip.clone()),
            kind: "tint".into(),
        },
    );
    let focus = Focus {
        clip: Some(&clip),
        layer: None,
    };
    let rows = of(&project, &State::default(), &focus);
    let row = rows
        .iter()
        .find(|row| row.id.ends_with("/colour") && !row.id.contains("generator"))
        .expect("the tint's colour");
    let tint = row.id.clone();
    for op in row.colour_edits("@new", "m1").unwrap() {
        put(&mut project, op);
    }
    let mut state = State::default();
    state.open.insert(format!("{tint}/palette"));
    let rows = of(&project, &state, &focus);
    assert!(rows.iter().any(|r| r.id == format!("{tint}/palette")));
    assert!(rows.iter().any(|r| r.id == format!("{tint}/via-master")));
    assert!(
        !rows
            .iter()
            .any(|r| r.id.starts_with(&format!("{tint}/fader/")))
    );
}

#[test]
fn a_live_input_should_pick_its_camera_from_the_ones_listed() {
    let (mut project, layer, _) = strobe();
    let column = project.vj.decks[0].columns[1].id.clone();
    put(
        &mut project,
        VjOp::PlaceGenerator {
            generator: serde_json::from_value(
                serde_json::json!({ "kind": "liveInput", "device": "gone" }),
            )
            .unwrap(),
            layer,
            column,
        },
    );
    let clip = project.vj.layers[0].clips[1].id.clone();
    let focus = Focus {
        clip: Some(&clip),
        layer: None,
    };
    // With no camera listed the name is typed.
    let typed = of(&project, &State::default(), &focus);
    assert!(
        matches!(
            find(&typed, "/fit").pick(2),
            Some(VjOp::ClipFit {
                fit: Some(xhape_project::VideoFit::Fill),
                ..
            })
        ),
        "a camera is sized as a video"
    );
    assert!(matches!(
        find(&typed, "/generator/device").control,
        Control::Text { .. }
    ));
    let state = State {
        cameras: vec![("video0".into(), "USB camera".into())],
        ..State::default()
    };
    let rows = of(&project, &state, &focus);
    let Control::Select {
        options,
        current,
        pick,
    } = &find(&rows, "/generator/device").control
    else {
        panic!("a dropdown");
    };
    // The camera that is not plugged in stays first and current; the listed one can be picked.
    assert_eq!(
        (options.len(), options[0].word.clone(), *current),
        (2, Word::raw("gone"), Some(0))
    );
    let Some(VjOp::ClipGenerator { generator, .. }) = pick(1) else {
        panic!("a pick edits the generator");
    };
    assert!(matches!(generator, Generator::LiveInput { device, .. } if device == "video0"));
    // Every source can show only its people.
    assert!(matches!(
        find(&rows, "/generator/peopleOnly").control,
        Control::Flag { .. }
    ));
    // What is behind them is asked once only they show.
    assert!(!rows.iter().any(|row| row.id.ends_with("/background")));
    let people = find(&rows, "/generator/peopleOnly").flag(true).unwrap();
    let mut only = project.clone();
    put(&mut only, people);
    let focus = Focus {
        clip: Some(&clip),
        layer: None,
    };
    let Some(VjOp::ClipGenerator { generator, .. }) =
        find(&of(&only, &state, &focus), "/generator/background").pick(1)
    else {
        panic!("a background can be picked");
    };
    assert!(matches!(
        generator,
        Generator::LiveInput {
            background: xhape_project::generator::Background::Blurred,
            ..
        }
    ));
    // What only NDI has, and its link, show with a source of it.
    let has = |rows: &[Row], name: &str| rows.iter().any(|r| r.id.ends_with(name));
    let ndi = [
        "/generator/sound",
        "/generator/lowBandwidth",
        "/generator/ndi",
    ];
    assert!(ndi.iter().all(|name| !has(&rows, name)));
    let source = serde_json::json!({ "kind": "liveInput", "device": "ndi:STAGE (Camera)" });
    put(
        &mut project,
        VjOp::ClipGenerator {
            clip: clip.clone(),
            generator: serde_json::from_value(source).unwrap(),
        },
    );
    let focus = Focus {
        clip: Some(&clip),
        layer: None,
    };
    let rows = of(&project, &state, &focus);
    assert!(ndi.iter().all(|name| has(&rows, name)));
}

// ---- The controls graphs expose ----

/// A copy of a built-in graph as `kind` named `id`, with a number (0 to 2) and a toggle exposed on its first node.
fn exposing(id: &str, kind: PatchKind) -> Patch {
    let mut patch = match kind {
        PatchKind::Generator => &xhape_project::graph::generator_presets()[0],
        PatchKind::Effect => &xhape_project::graph::effect_presets()[0],
        PatchKind::Mixer => &xhape_project::graph::mixer_presets()[0],
    }
    .clone();
    patch.id = id.into();
    patch.exposed.clear();
    let wired = patch.edges.clone();
    let node = patch
        .nodes
        .iter_mut()
        .find(|node| node.values.len() > 1)
        .expect("a node with inputs");
    let mut inputs = node
        .values
        .keys()
        .filter(|input| {
            !wired
                .iter()
                .any(|edge| edge.to == node.id && edge.input == **input)
        })
        .cloned()
        .collect::<Vec<_>>()
        .into_iter();
    for (name, control) in [
        (
            "Size",
            xhape_project::graph::Control::Number { min: 0.0, max: 2.0 },
        ),
        ("Flip", xhape_project::graph::Control::Toggle),
    ] {
        let input = inputs.next().expect("a free input");
        node.values.insert(input.clone(), 1.0);
        patch.exposed.push(ExposedInput {
            node: node.id.clone(),
            input,
            name: name.into(),
            control,
        });
    }
    patch
}

fn graphs_show() -> (Project, String, String) {
    let (mut project, layer, clip) = strobe();
    let vj = &mut project.vj;
    vj.graphs.patches = vec![
        exposing("gen", PatchKind::Generator),
        exposing("fx", PatchKind::Effect),
        exposing("mix", PatchKind::Mixer),
    ];
    vj.graphs.active.insert(PatchKind::Mixer, "mix".into());
    vj.layers[0].clips[0].generator = Some(
        serde_json::from_value(serde_json::json!({ "kind": "graph", "patch": "gen" })).unwrap(),
    );
    for op in [
        VjOp::AddGraphEffect {
            target: EffectTarget::Clip(clip.clone()),
            patch: "fx".into(),
        },
        VjOp::LayerMixer {
            layer: layer.clone(),
            mixer: Some(LayerMixer {
                patch: "mix".into(),
                values: Default::default(),
            }),
        },
        VjOp::LayerTransitionMixer {
            layer: layer.clone(),
            mixer: Some(LayerMixer {
                patch: "mix".into(),
                values: Default::default(),
            }),
        },
        VjOp::GroupLayers {
            layers: vec![layer.clone()],
        },
    ] {
        put(&mut project, op);
    }
    let group = project.vj.groups[0].id.clone();
    put(
        &mut project,
        VjOp::GroupMixer {
            group,
            mixer: Some(LayerMixer {
                patch: "mix".into(),
                values: Default::default(),
            }),
        },
    );
    (project, layer, clip)
}

/// The rows of the number and the toggle the graph `patch` exposes, on `tab`; `under` is in the id of the rows.
fn exposed_rows(project: &Project, tab: Tab, under: &str, patch: &str) -> (Row, Row) {
    let layer = project.vj.layers[0].id.clone();
    let clip = project.vj.layers[0].clips[0].id.clone();
    let focus = Focus {
        clip: Some(&clip),
        layer: Some(&layer),
    };
    let state = State {
        tab,
        group: Some(project.vj.groups[0].id.clone()),
        ..State::default()
    };
    let rows = of(project, &state, &focus);
    let patch = project
        .vj
        .graphs
        .patches
        .iter()
        .find(|p| p.id == patch)
        .unwrap();
    let row =
        |at: usize| find(&rows, &format!("{under}/graph/{}", patch.exposed[at].key())).clone();
    (row(0), row(1))
}

#[test]
fn each_owner_of_a_graph_should_keep_its_own_values_of_the_controls_it_exposes() {
    let (mut project, _, _) = graphs_show();
    let effect = project.vj.layers[0].clips[0].effects[0].id.clone();
    let shared = project.vj.graphs.clone();
    for (tab, under, patch, modulated) in [
        (Tab::Clip, "/generator", "gen", true),
        (Tab::Clip, effect.as_str(), "fx", true),
        (Tab::Layer, "/mixer", "mix", true),
        (Tab::Layer, "/transitionMixer", "mix", false),
        (Tab::Group, "/mixer", "mix", false),
    ] {
        let (number, toggle) = exposed_rows(&project, tab, under, patch);
        assert_eq!(number.label, Word::raw("Size"));
        let field = number.number(0).unwrap();
        assert_eq!((field.value, field.max), (1.0, 2.0), "the graph's default");
        assert!(field.map.is_some() && toggle.map.is_some(), "{tab:?}");
        assert_eq!(field.modulation.is_some(), modulated, "{tab:?}");
        put(&mut project, field.at(9.0).unwrap());
        // The number that was set stays when the toggle is flipped.
        let (_, toggle) = exposed_rows(&project, tab, under, patch);
        put(&mut project, toggle.flag(false).unwrap());
        let (number, toggle) = exposed_rows(&project, tab, under, patch);
        assert_eq!(number.number(0).unwrap().value, 2.0, "{tab:?}");
        assert!(matches!(toggle.control, Control::Flag { on: false, .. }));
    }
    assert_eq!(project.vj.graphs, shared, "the graphs keep their defaults");
}

#[test]
fn a_modulated_graph_control_should_open_its_modulation() {
    let (mut project, layer, clip) = graphs_show();
    let (number, _) = exposed_rows(&project, Tab::Clip, "/generator", "gen");
    let start = number.number(0).unwrap().modulation.clone().unwrap();
    put(&mut project, start.start.unwrap());
    let field = project.vj.layers[0].clips[0].modulation.keys().next();
    let target = ModTarget::Clip {
        clip: clip.clone(),
        field: field.unwrap().clone(),
    };
    let mut state = State::default();
    state.open.insert(modulation::key(&target));
    let focus = Focus {
        clip: Some(&clip),
        layer: Some(&layer),
    };
    assert!(
        of(&project, &state, &focus)
            .iter()
            .any(|row| row.depth == 1)
    );
}

#[test]
fn a_control_of_the_composition_mixer_should_be_a_step_of_the_main_history() {
    let scratch = tempfile::tempdir().unwrap();
    let app = App::new(crate::Paths {
        data: scratch.path().join("data"),
        logs: scratch.path().join("logs"),
        cache: scratch.path().join("cache"),
    });
    let new = app
        .project_new("Show".into(), FrameRate::Fps25, Some(ProjectMode::Vj))
        .unwrap();
    let id = Some(new.project.meta.id.clone());
    app.graph_save(exposing("mix", PatchKind::Mixer), None, id.clone())
        .unwrap();
    app.graph_activate("mix", id).unwrap();
    let mut project = new.project;
    project.vj.graphs = app
        .session()
        .lock()
        .unwrap()
        .vj_project()
        .unwrap()
        .vj
        .graphs
        .clone();
    let mut document = Document::new(project);
    let value = |project: &Project| {
        let state = State {
            tab: Tab::Composition,
            ..State::default()
        };
        let nothing = Focus {
            clip: None,
            layer: None,
        };
        let rows = of(project, &state, &nothing);
        let key = project.vj.graphs.patches[0].exposed[0].key();
        let row = find(&rows, &format!("composition/graph/{key}"));
        row.number(0).unwrap().clone()
    };
    let start = value(document.project());
    assert!(drag(&app, &mut document, start.at(0.4).unwrap()).unwrap());
    commit(&app, &mut document, start.at(0.2).unwrap(), true).unwrap();
    assert!((value(document.project()).value - 0.2).abs() < 1e-6);
    let graphs = document.project().vj.graphs.clone();
    document.undo();
    assert_eq!(value(document.project()).value, 1.0);
    // The backend keeps its library, so the step reaches it as edits.
    let edits = crate::history::shared_edits(&graphs, &document.project().vj.graphs);
    assert_eq!(edits.len(), 1);
    app.project_sync(document.project().clone()).unwrap();
    for op in edits {
        app.vj_edit(None, op).unwrap();
    }
    let kept = app.graph_patches().unwrap();
    assert_eq!(kept, document.project().vj.graphs.patches);
    document.redo();
    assert!((value(document.project()).value - 0.2).abs() < 1e-6);
}

#[test]
fn a_graph_with_a_media_node_should_offer_the_images_of_the_show() {
    let (mut project, _, clip) = strobe();
    project.vj.layers[0].clips[0].generator = Some(
        serde_json::from_value(
            serde_json::json!({ "kind": "graph", "patch": "builtin/logo-rain" }),
        )
        .unwrap(),
    );
    project.videos.push(
        serde_json::from_value(serde_json::json!({
            "id": "logo", "name": "Logo", "file": "video/logo_Logo.png"
        }))
        .unwrap(),
    );
    let focus = Focus {
        clip: Some(&clip),
        layer: None,
    };
    let image = |project: &Project| {
        let rows = of(project, &State::default(), &focus);
        let row = find(&rows, "/generator/media/logo").clone();
        let Control::Select {
            options,
            current,
            pick,
        } = row.control
        else {
            panic!("a list of images");
        };
        (options, current.unwrap(), pick)
    };
    let (options, current, pick) = image(&project);
    assert_eq!(options[current].word, Word::key("vj.card.logoNone"));
    assert!(pick(current).is_none(), "nothing to choose there");
    let at = options
        .iter()
        .position(|option| option.word == Word::raw("Logo"))
        .unwrap();
    put(&mut project, pick(at).unwrap());
    let (options, current, _) = image(&project);
    assert_eq!(options[current].word, Word::raw("Logo"));
    // A new value of a control keeps the image.
    let rows = of(&project, &State::default(), &focus);
    let Control::Numbers(numbers) = &find(&rows, "/graph/output.size").control else {
        panic!("a number");
    };
    put(&mut project, (numbers[0].set)(0.3).unwrap());
    let (options, current, _) = image(&project);
    assert_eq!(options[current].word, Word::raw("Logo"));
    project.videos.retain(|video| video.id != "logo");
    let (options, current, _) = image(&project);
    assert_eq!(options[current].word, Word::key("output.state.missing"));
}

#[test]
fn the_transport_of_a_clip_made_of_particles_should_have_no_strip_nor_random_slices() {
    for generator in [
        r#"{"kind":"particles"}"#,
        r#"{"kind":"graph","patch":"builtin/logo-rain"}"#,
        r#"{"kind":"animatedText","motion":"rain"}"#,
    ] {
        let (mut project, _, clip) = strobe();
        project.vj.layers[0].clips[0].generator = Some(serde_json::from_str(generator).unwrap());
        let focus = Focus {
            clip: Some(&clip),
            layer: None,
        };
        let rows = of(&project, &State::default(), &focus);
        let shown = |end: &str| rows.iter().any(|row| row.id == format!("{clip}/{end}"));
        for there in ["transport", "duration", "direction", "speed"] {
            assert!(shown(there), "{generator}: {there}");
        }
        for gone in ["strip", "region", "cues", "playback"] {
            assert!(!shown(gone), "{generator}: {gone}");
        }
        let direction = find(&rows, "/direction");
        let picked = [0, 1, 2, 3].map(|at| match direction.pick(at) {
            Some(VjOp::ClipDirection { direction, .. }) => Some(direction),
            _ => None,
        });
        use xhape_project::vj::Direction::{Forward, Pause, Reverse};
        assert_eq!(picked, [Some(Reverse), Some(Pause), Some(Forward), None]);
    }
}

#[test]
fn a_text_that_rains_should_show_the_settings_of_the_rain_and_not_those_of_its_place() {
    let (mut project, _, clip) = strobe();
    let mut shown = |motion: &str| {
        project.vj.layers[0].clips[0].generator = Some(
            serde_json::from_value(serde_json::json!({ "kind": "animatedText", "motion": motion }))
                .unwrap(),
        );
        let focus = Focus {
            clip: Some(&clip),
            layer: None,
        };
        let rows = of(&project, &State::default(), &focus);
        let has = |name: &str| {
            rows.iter()
                .any(|row| row.id == format!("{clip}/generator/{name}"))
        };
        let rain = ["density", "turnsY", "thickness", "light"].map(has);
        let place = [
            "enter",
            "exit",
            "order",
            "transition",
            "positionX",
            "rotation",
        ]
        .map(has);
        (rain, place, has("by") && has("size"))
    };
    assert_eq!(shown("rain"), ([true; 4], [false; 6], true));
    assert_eq!(shown("wave"), ([false; 4], [true; 6], true));
}

#[test]
fn an_outline_and_a_chaser_should_choose_their_slices() {
    let screen = |id: &str, name: &str, slices: &[&str]| {
        let slices: Vec<_> = slices
            .iter()
            .map(|slice| {
                serde_json::json!({
                    "id": slice, "name": slice.to_uppercase(),
                    "input": { "x": 0.0, "y": 0.0, "width": 1.0, "height": 1.0 },
                    "corners": [{"x":0.0,"y":0.0},{"x":1.0,"y":0.0},{"x":1.0,"y":1.0},{"x":0.0,"y":1.0}],
                })
            })
            .collect();
        serde_json::from_value(
            serde_json::json!({ "id": id, "name": name, "enabled": true, "slices": slices }),
        )
        .unwrap()
    };
    let one = vec![screen("main", "Wall", &["full", "left", "right"])];
    // The title and the items (their words and ticks) of the row, and the slices left by pressing item `at`.
    let row = |kind: &str, slices: &[&str], screens: &[VideoScreen], at: usize| {
        let (mut project, _, clip) = strobe();
        project.vj.layers[0].clips[0].generator =
            serde_json::from_value(serde_json::json!({ "kind": kind, "slices": slices })).unwrap();
        let state = State {
            screens: screens.to_vec(),
            ..State::default()
        };
        let focus = Focus {
            clip: Some(&clip),
            layer: None,
        };
        let rows = of(&project, &state, &focus);
        let row = find(&rows, "/generator/slices");
        let Control::Menu {
            title,
            items,
            ticks: true,
        } = &row.control
        else {
            panic!("a list of ticks");
        };
        let Do::Edit(VjOp::ClipGenerator { generator, .. }) = row.press(at, false) else {
            panic!("a tick edits the generator");
        };
        let (Generator::Outline { slices, .. } | Generator::Chaser { slices, .. }) = generator
        else {
            panic!("the same generator");
        };
        let items: Vec<_> = items.iter().map(|i| (i.word.clone(), i.on)).collect();
        (title.clone(), items, slices)
    };
    let every = Word::key("vj.gen.slicesAll");
    for kind in ["outline", "chaser"] {
        let (title, items, slices) = row(kind, &[], &one, 2);
        assert_eq!(title, every);
        assert_eq!(
            items,
            [
                (every.clone(), true),
                (Word::raw("FULL"), false),
                (Word::raw("LEFT"), false),
                (Word::raw("RIGHT"), false),
            ]
        );
        assert_eq!(slices, ["left"]);
        let (title, _, slices) = row(kind, &["left", "gone"], &one, 3);
        assert_eq!(title, Word::join(vec![Word::raw("LEFT")], ", "));
        assert_eq!(slices, ["left", "right"], "what is gone is dropped");
        assert!(row(kind, &["left"], &one, 2).2.is_empty(), "back to all");
        assert!(row(kind, &["left", "right"], &one, 0).2.is_empty());
        assert_eq!(
            row(kind, &["gone"], &one, 1).0,
            Word::key("vj.gen.slicesGone")
        );
    }
    let two = [one[0].clone(), screen("b", "Floor", &["strip"])];
    assert_eq!(
        row("outline", &[], &two, 4).1[4].0,
        Word::raw("Floor · STRIP")
    );

    let (mut project, _, clip) = strobe();
    project.vj.layers[0].clips[0].generator =
        serde_json::from_value(serde_json::json!({ "kind": "outline" })).unwrap();
    let focus = Focus {
        clip: Some(&clip),
        layer: None,
    };
    let rows = of(&project, &State::default(), &focus);
    let row = find(&rows, "/generator/slices");
    assert!(matches!(row.control, Control::Note));
    assert_eq!(row.label, Word::key("vj.gen.slicesNone"));
}

#[test]
fn the_dmx_viewer_should_name_what_each_channel_of_its_universe_drives() {
    let (mut project, layer, clip) = strobe();
    let mapping = |channel: u16, fine: Option<u16>, universe: u16, target: serde_json::Value| {
        serde_json::from_value::<xhape_project::vj_mapping::Mapping>(serde_json::json!({
            "id": format!("m{universe}:{channel}"),
            "source": { "type": "artnet", "universe": universe, "channel": channel, "fine": fine },
            "target": target, "min": 0.0, "max": 1.0,
        }))
        .unwrap()
    };
    let master = serde_json::json!({ "kind": "layerMaster", "layer": layer });
    let launch = serde_json::json!({ "kind": "clipLaunch", "clip": clip });
    let mut parked = mapping(9, None, 1, launch.clone());
    parked.parked = true;
    project.vj.mappings = vec![
        mapping(1, Some(2), 1, master.clone()),
        mapping(2, None, 1, launch),
        mapping(5, None, 0, master),
        parked,
    ];

    let uses = dmx_uses(&project.vj, &project.videos, 1);
    let said = |channel: u16| -> Vec<String> {
        let words = uses[&channel].iter();
        words
            .map(|word| {
                word.text(&|key| key.to_owned(), &|key, value| {
                    format!("{key} {value}")
                })
            })
            .collect()
    };
    assert_eq!(uses.keys().copied().collect::<Vec<_>>(), vec![1, 2]);
    assert!(said(1)[0].starts_with("DMX 1:1/2 → "), "{:?}", said(1));
    assert_eq!(said(2).len(), 2);
    assert!(said(2)[1].starts_with("DMX 1:2 → "));
}
