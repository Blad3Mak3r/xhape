use xhape_project::mapping::{
    MappingOp, MaskOp, NDI_DISPLAY, SPOUT_DISPLAY, ScreenOp, Size, VideoScreen,
};

use super::super::select::{Selection, Surface};

use super::*;
use crate::video::{Display, NdiAudience, ScreenStatus, VideoOutputStatus};

fn screen() -> VideoScreen {
    serde_json::from_value(serde_json::json!({
        "id": "s2", "name": "Wall", "enabled": true,
        "slices": [{
            "id": "a", "name": "Slice 1",
            "input": { "x": 0.0, "y": 0.0, "width": 0.5, "height": 0.5 },
            "corners": [{"x":0.0,"y":0.0},{"x":0.5,"y":0.0},{"x":0.5,"y":0.5},{"x":0.0,"y":0.5}],
        }],
        "masks": [{ "id": "m", "name": "Mask 1", "points": [
            {"x":0.4,"y":0.4},{"x":0.9,"y":0.4},{"x":0.9,"y":0.9}] }],
    }))
    .unwrap()
}

fn status() -> VideoOutputStatus {
    VideoOutputStatus {
        displays: vec![
            Display {
                id: "d1".into(),
                width: 1920,
                height: 1080,
                main: true,
            },
            Display {
                id: "d2".into(),
                width: 1280,
                height: 720,
                main: false,
            },
        ],
        screens: vec![ScreenStatus {
            id: "s2".into(),
            name: "Wall".into(),
            chosen: Some("d2".into()),
            fullscreen: None,
            open: true,
            missing: false,
            error: None,
            ndi: None,
        }],
        decoding: Some("cpu".into()),
    }
}

fn context<'a>(screen: &'a VideoScreen, status: &'a VideoOutputStatus) -> Context<'a> {
    Context {
        screen,
        status: Some(status),
        picture: Size {
            width: 1920.0,
            height: 1080.0,
        },
        display: Size {
            width: 1280.0,
            height: 720.0,
        },
        overlaps: true,
        images: vec![("img".into(), "logo.png".into())],
        screens: std::slice::from_ref(screen),
        fixtures: &[],
        library: &[],
        vj: None,
    }
}

fn text_of(row: &Row) -> &str {
    match &row.body {
        Body::Text { value, .. } => value,
        _ => panic!("not a text row"),
    }
}

#[test]
fn a_slice_shows_its_pixels_and_a_typed_value_goes_to_the_backend_as_the_text() {
    let (screen, status) = (screen(), status());
    let selection = Selection::default().pick_surface(&Surface::slice("a"), false, false);
    let rows = rows(&selection, &context(&screen, &status));
    assert_eq!(text_of(&rows[0]), "Slice 1");
    // The actions dropdown comes right after the name.
    assert!(matches!(rows[1].body, Body::Menu { .. }));
    // Then the shape, which a plain slice has as a rectangle.
    assert!(matches!(
        rows[3].body,
        Body::Select {
            current: Some(0),
            ..
        }
    ));
    // The input rectangle, in pixels of the composition: x, y, width, height.
    let shown: Vec<&str> = rows[8..12].iter().map(text_of).collect();
    assert_eq!(shown, ["0", "0", "960", "540"]);
    let outcome = rows[10].written("1000");
    let Outcome::Edit(Request::Mapping { screen, op }, After::Nothing) = outcome else {
        panic!("{outcome:?}");
    };
    assert_eq!(screen, "s2");
    let MappingOp::SetInputValue { text, size, .. } = op else {
        panic!("{op:?}");
    };
    assert_eq!((text.as_str(), size.width), ("1000", 1920.0));
    // The turn of the part, then that of the slice on the screen over its corners.
    assert_eq!((text_of(&rows[12]), text_of(&rows[14])), ("0", "0"));
    let turns = [rows[12].written("30"), rows[14].written("30")];
    assert!(matches!(
        &turns,
        [
            Outcome::Edit(
                Request::Mapping {
                    op: MappingOp::SetInputRotation { .. },
                    ..
                },
                _
            ),
            Outcome::Edit(
                Request::Mapping {
                    op: MappingOp::SetOutputRotation { .. },
                    ..
                },
                _
            )
        ]
    ));
    // The corners are in pixels of the display the screen is on.
    assert_eq!(text_of(&rows[15 + 2]), "640");
}

#[test]
fn deleting_a_slice_lets_go_of_the_selection() {
    let (screen, status) = (screen(), status());
    let selection = Selection::default().pick_surface(&Surface::slice("a"), false, false);
    let rows = rows(&selection, &context(&screen, &status));
    let actions = rows
        .iter()
        .find(|row| matches!(&row.body, Body::Menu { .. }))
        .unwrap();
    // Hide, Reset corners, a rule, then the delete, which comes last and apart.
    let Body::Menu { items, .. } = &actions.body else {
        unreachable!()
    };
    assert_eq!(items.len(), 4);
    assert!(items[2].is_none());
    assert_eq!(
        items[3].as_ref().unwrap().text,
        Word::Key("setup.video.removeSlice")
    );
    assert_eq!(actions.pressed(2), Outcome::Nothing);
    let Outcome::Edit(Request::Mapping { op, .. }, after) = actions.pressed(3) else {
        panic!("not an edit");
    };
    assert_eq!(op, MappingOp::Remove { id: "a".into() });
    assert_eq!(after, After::Clear);
}

#[test]
fn the_test_card_edits_send_the_whole_card_with_the_one_change() {
    let (screen, status) = (screen(), status());
    let selection = Selection::default().pick_surface(&Surface::slice("a"), false, false);
    let rows = rows(&selection, &context(&screen, &status));
    let show = rows
        .iter()
        .find(|row| row.label == Word::Key("vj.card.show"))
        .unwrap();
    assert_eq!(show.body, Body::Flag(false));
    let Outcome::Edit(Request::Mapping { op, .. }, _) = show.flipped(true) else {
        panic!("not an edit");
    };
    let MappingOp::SetTestCard { id, card } = op else {
        panic!("{op:?}");
    };
    assert_eq!(id, "a");
    assert!(card.show);
    // The slider takes a place along its range.
    let slider = rows
        .iter()
        .find(|row| row.label == Word::Key("vj.card.labelY"))
        .unwrap();
    let Outcome::Edit(Request::Mapping { op, .. }, _) = slider.slid(0.25) else {
        panic!("not an edit");
    };
    let MappingOp::SetTestCard { card, .. } = op else {
        panic!("{op:?}");
    };
    assert_eq!(card.label_y, 25);
}

#[test]
fn a_custom_fill_asks_for_its_colour_and_a_pattern_does_not() {
    let (mut screen, status) = (screen(), status());
    let selection = Selection::default().pick_surface(&Surface::slice("a"), false, false);
    let has = |rows: &[Row], key: &'static str| rows.iter().any(|r| r.label == Word::Key(key));
    let before = rows(&selection, &context(&screen, &status));
    assert!(!has(&before, "vj.card.custom") && has(&before, "vj.card.cabinet"));
    screen.slices[0].test_card.mode = xhape_project::mapping::CardMode::Custom;
    let after = rows(&selection, &context(&screen, &status));
    assert!(has(&after, "vj.card.custom") && !has(&after, "vj.card.cabinet"));
}

#[test]
fn a_mask_keeps_three_points_and_adding_one_picks_the_next() {
    let (screen, status) = (screen(), status());
    let selection = Selection::default().pick_point(&Surface::mask("m"), 1, false);
    let rows = rows(&selection, &context(&screen, &status));
    let actions = rows
        .iter()
        .find(|r| matches!(&r.body, Body::Menu { .. }))
        .unwrap();
    let Body::Menu { items, .. } = &actions.body else {
        unreachable!()
    };
    // Hide, Add point, Remove point, Fill the screen, a rule, Delete mask.
    assert_eq!(items.len(), 6);
    assert!(
        items[2].as_ref().unwrap().disabled,
        "three points are the least"
    );
    assert!(items[4].is_none());
    let Outcome::Edit(Request::Mask { op, .. }, after) = actions.pressed(1) else {
        panic!("not an edit");
    };
    assert_eq!(
        op,
        MaskOp::AddPoint {
            id: "m".into(),
            after: 1,
            along: 0.5
        }
    );
    assert_eq!(after, After::Points(vec![2]));
    // Invert is a switch of its own.
    let invert = rows
        .iter()
        .find(|r| r.label == Word::Key("setup.video.invertMask"))
        .unwrap();
    let Outcome::Edit(Request::Mask { op, .. }, _) = invert.flipped(true) else {
        panic!("not an edit");
    };
    assert_eq!(
        op,
        MaskOp::SetInvert {
            id: "m".into(),
            invert: true
        }
    );
}

#[test]
fn no_choice_of_three_or_more_is_a_row_of_keys() {
    let (screen, status) = (screen(), status());
    let selection = Selection::default().pick_surface(&Surface::slice("a"), false, false);
    let rows = rows(&selection, &context(&screen, &status));
    for row in &rows {
        if let Body::Keys(keys) = &row.body {
            assert!(keys.len() < 3, "{:?}", row.label);
        }
    }
    // The cabinet, the numbering and the guides are lists to pick from.
    for label in ["vj.card.cabinet", "vj.card.numbering", "vj.card.guide"] {
        let row = rows.iter().find(|r| r.label == Word::Key(label)).unwrap();
        assert!(matches!(row.body, Body::Select { .. }), "{label}");
    }
}

#[test]
fn the_layers_are_one_dropdown_that_says_which_are_on_and_flips_one() {
    let (screen, status) = (screen(), status());
    let selection = Selection::default().pick_surface(&Surface::slice("a"), false, false);
    let rows = rows(&selection, &context(&screen, &status));
    let layers = rows
        .iter()
        .find(|r| r.label == Word::Key("vj.card.layers"))
        .unwrap();
    let Body::Multi { keys, summary } = &layers.body else {
        panic!("not a multi");
    };
    assert_eq!(keys.len(), 8);
    let on: Vec<&Key> = keys.iter().filter(|k| k.on).collect();
    let Word::List(shown, more) = summary else {
        panic!("{summary:?}");
    };
    assert_eq!(shown.len(), on.len().min(2));
    assert_eq!(*more, on.len().saturating_sub(2));
    // The first key is the grid; flipping it sends the card with it the other way.
    let was = keys[0].on;
    let Outcome::Edit(Request::Mapping { op, .. }, _) = layers.pressed(0) else {
        panic!("not an edit");
    };
    let MappingOp::SetTestCard { card, .. } = op else {
        panic!("{op:?}");
    };
    assert_eq!(card.layers.grid, !was);
    // The parts of the label are the other dropdown, there while the label layer is on.
    let label = rows
        .iter()
        .find(|r| r.label == Word::Key("vj.card.label"))
        .unwrap();
    assert!(matches!(&label.body, Body::Multi { keys, .. } if keys.len() == 3));
}

#[test]
fn auto_colour_is_a_switch_and_off_keeps_the_colour_it_has() {
    let (screen, status) = (screen(), status());
    let selection = Selection::default().pick_surface(&Surface::slice("a"), false, false);
    let rows = rows(&selection, &context(&screen, &status));
    let auto = rows
        .iter()
        .find(|r| r.label == Word::Key("vj.card.auto"))
        .unwrap();
    assert_eq!(auto.body, Body::Flag(true));
    let Outcome::Edit(Request::Mapping { op, .. }, _) = auto.flipped(false) else {
        panic!("not an edit");
    };
    let MappingOp::SetTestCard { card, .. } = op else {
        panic!("{op:?}");
    };
    assert!(card.base.starts_with('#'), "{}", card.base);
    let Outcome::Edit(Request::Mapping { op, .. }, _) = auto.flipped(true) else {
        panic!("not an edit");
    };
    let MappingOp::SetTestCard { card, .. } = op else {
        panic!("{op:?}");
    };
    assert!(card.base.is_empty());
}

#[test]
fn a_screen_names_its_display_and_a_pick_assigns_it() {
    let (screen, status) = (screen(), status());
    let rows = rows(&Selection::default(), &context(&screen, &status));
    let display = rows
        .iter()
        .find(|r| r.label == Word::Key("setup.video.display"))
        .unwrap();
    let Body::Select { options, current } = &display.body else {
        panic!("not a select");
    };
    // Off, the two displays, NDI and, on Windows, Spout.
    assert_eq!(options.len(), 4 + usize::from(cfg!(windows)));
    assert_eq!(*current, Some(2));
    let Outcome::Edit(Request::Screen(op), _) = display.picked(1) else {
        panic!("not an edit");
    };
    assert_eq!(
        op,
        ScreenOp::Display {
            id: "s2".into(),
            display: Some("d1".into())
        }
    );
    let Outcome::Edit(Request::Screen(op), _) = display.picked(0) else {
        panic!("not an edit");
    };
    assert_eq!(
        op,
        ScreenOp::Display {
            id: "s2".into(),
            display: None
        }
    );
    // Only the screens that are not the main one can be removed, and the main one is picked after.
    let remove = rows.last().unwrap();
    let Outcome::Edit(Request::Screen(ScreenOp::Remove { id }), after) = remove.pressed(0) else {
        panic!("not a removal");
    };
    assert_eq!((id.as_str(), after), ("s2", After::Screen("main".into())));
}

#[test]
fn a_screen_sent_through_ndi_should_say_who_watches_and_have_no_window_mode() {
    let (screen, mut status) = (screen(), status());
    status.screens[0].chosen = Some(NDI_DISPLAY.into());
    status.screens[0].ndi = Some(NdiAudience {
        receivers: 2,
        program: true,
        preview: false,
    });
    let sent = rows(&Selection::default(), &context(&screen, &status));
    let has = |rows: &[Row], word: &Word| rows.iter().any(|row| row.label == *word);
    assert!(sent.iter().any(|row| matches!(
        &row.body,
        Body::Select {
            current: Some(3),
            ..
        }
    )));
    assert!(has(&sent, &Word::with("setup.video.ndiProgram", "2")));
    assert!(!has(&sent, &Word::Key("setup.video.windowMode")));
    assert!(has(&sent, &Word::Key("setup.video.transparent")));
    let windowed = rows(&Selection::default(), &context(&screen, &self::status()));
    assert!(!has(&windowed, &Word::Key("setup.video.transparent")));
    // Without the runtime it says what to install.
    status.screens[0].ndi = None;
    status.screens[0].missing = true;
    let missing = rows(&Selection::default(), &context(&screen, &status));
    assert!(has(&missing, &Word::Key("setup.video.ndiMissing")));
}

#[test]
fn a_screen_shared_through_spout_should_be_named_and_have_no_window_mode() {
    let (screen, mut status) = (screen(), status());
    status.screens[0].chosen = Some(SPOUT_DISPLAY.into());
    let shared = rows(&Selection::default(), &context(&screen, &status));
    let has = |rows: &[Row], word: &'static str| rows.iter().any(|row| row.label == k(word));
    assert!(shared.iter().any(
        |row| matches!(&row.body, Body::Select { options, current: Some(4) } if options.len() == 5)
    ));
    assert!(has(&shared, "setup.video.spoutOpen"));
    assert!(!has(&shared, "setup.video.windowMode"));
    // A show made on Windows and opened elsewhere.
    status.screens[0].open = false;
    status.screens[0].missing = true;
    let missing = rows(&Selection::default(), &context(&screen, &status));
    assert!(has(&missing, "setup.video.spoutMissing"));
}

#[test]
fn several_surfaces_have_only_a_count() {
    let (screen, status) = (screen(), status());
    let selection = Selection::default()
        .pick_surface(&Surface::slice("a"), false, false)
        .pick_surface(&Surface::mask("m"), true, false);
    let rows = rows(&selection, &context(&screen, &status));
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].label, Word::with("vj.ao.selectionCount", 2));
}

#[test]
fn the_logo_takes_the_images_of_the_media() {
    use xhape_project::VideoAsset;
    let asset = |id: &str, file: &str| VideoAsset {
        id: id.into(),
        name: id.into(),
        file: file.into(),
        link: None,
        bpm: None,
        favorite: false,
    };
    let found = images(&[
        asset("a", "video/a.mp4"),
        asset("b", "video/b.PNG"),
        asset("c", "video/noext"),
        asset("d", "video/d.svg"),
    ]);
    assert_eq!(
        found.iter().map(|(id, _)| id.as_str()).collect::<Vec<_>>(),
        ["b", "d"]
    );
}

#[test]
fn a_slice_picks_the_picture_it_cuts_from_the_composition_and_the_layers_of_the_grid() {
    use xhape_project::mapping::SliceSource;
    let vj = xhape_project::vj::Vj {
        layers: serde_json::from_value(serde_json::json!([
            {"id": "l1", "clips": []},
            {"id": "l2", "name": "Back", "clips": []},
        ]))
        .unwrap(),
        ..Default::default()
    };
    let (screen, status) = (screen(), status());
    let selection = Selection::default().pick_surface(&Surface::slice("a"), false, false);
    let ctx = Context {
        vj: Some(&vj),
        ..context(&screen, &status)
    };
    let rows = rows(&selection, &ctx);
    let row = rows
        .iter()
        .find(|row| row.label == Word::Key("setup.video.source"))
        .expect("a slice has a source");
    let Body::Select { options, current } = &row.body else {
        panic!("a dropdown");
    };
    // The composition first, then the layers from the top of the grid down.
    assert_eq!(*current, Some(0));
    assert_eq!(options[0], Word::Key("setup.video.sourceComposition"));
    assert_eq!(options[1], Word::Raw("Back".into()));
    let Outcome::Edit(Request::Mapping { op, .. }, _) = row.picked(2) else {
        panic!("an edit");
    };
    assert_eq!(
        op,
        MappingOp::SetSource {
            id: "a".into(),
            source: SliceSource::Layer("l1".into())
        }
    );
    // Without a grid, there is nothing to choose.
    let plain = super::rows(&selection, &context(&screen, &status));
    assert!(
        plain
            .iter()
            .all(|row| row.label != Word::Key("setup.video.source"))
    );
}

/// The row whose label is the words of `key`.
fn labelled<'a>(rows: &'a [Row], key: &'static str) -> &'a Row {
    rows.iter()
        .find(|row| matches!(&row.label, Word::Key(k) | Word::Args(k, _) if *k == key))
        .unwrap()
}

#[test]
fn a_slice_that_uses_a_fixture_leaves_its_shape_to_it_and_says_what_it_clashes_with() {
    use xhape_project::mapping::{Fixture, FixtureOp, PixelMap, PixelShape};
    let mut screen = screen();
    let map = PixelMap {
        host: "node".into(),
        ..PixelMap::default()
    };
    screen.slices[0].pixels = Some(map.clone());
    let mut other = screen.slices[0].clone();
    (other.id, other.name) = ("b".into(), "Strip".into());
    screen.slices.push(other);
    let status = status();
    let fixtures = [Fixture {
        id: "f".into(),
        name: "Bar".into(),
        shape: PixelShape::default(),
    }];
    let picked = Selection::default().pick_surface(&Surface::slice("a"), false, false);
    let mut ctx = context(&screen, &status);
    ctx.fixtures = &fixtures;
    let own = rows(&picked, &ctx);
    assert_eq!(
        labelled(&own, "vj.pixels.clash").body,
        Body::Fact(Word::raw("Strip"))
    );
    let chosen = PixelMap {
        fixture: Some("f".into()),
        ..map
    };
    assert_eq!(
        labelled(&own, "vj.fixture.title").picked(1),
        mapping(
            "s2",
            MappingOp::SetPixels {
                id: "a".into(),
                pixels: Some(chosen.clone())
            }
        )
    );

    let mut linked = screen.clone();
    linked.slices[0].pixels = Some(chosen);
    let mut ctx = context(&linked, &status);
    ctx.fixtures = &fixtures;
    let used = rows(&picked, &ctx);
    assert!(
        !used
            .iter()
            .any(|row| row.label == Word::Key("vj.pixels.columns"))
    );
    assert!(
        used.iter()
            .any(|row| row.pressed(0) == Outcome::ShowFixture("f".into()))
    );

    // The fixture's own rows edit it, one field at a time.
    let shown = fixture_rows(Some(&fixtures[0]), &ctx);
    let shape = PixelShape {
        columns: 8,
        ..PixelShape::default()
    };
    assert_eq!(
        labelled(&shown, "vj.pixels.columns").written("8"),
        Outcome::Edit(
            Request::Fixture(FixtureOp::SetShape {
                id: "f".into(),
                shape
            }),
            After::Nothing
        )
    );
}
