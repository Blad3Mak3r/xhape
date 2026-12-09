use xhape_project::mapping::{MappingOp, MaskOp, ScreenOp, Size, VideoScreen};

use super::super::select::{Selection, Surface};

use super::*;
use crate::video::{Display, ScreenStatus, VideoOutputStatus};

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
        images: vec![("img".into(), "logo.png".into())],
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
    // The input rectangle, in pixels of the composition: x, y, width, height.
    let shown: Vec<&str> = rows[2..6].iter().map(text_of).collect();
    assert_eq!(shown, ["0", "0", "960", "540"]);
    let outcome = rows[4].written("1000");
    let Outcome::Edit(Request::Mapping { screen, op }, After::Nothing) = outcome else {
        panic!("{outcome:?}");
    };
    assert_eq!(screen, "s2");
    let MappingOp::SetInputValue { text, size, .. } = op else {
        panic!("{op:?}");
    };
    assert_eq!((text.as_str(), size.width), ("1000", 1920.0));
    // The corners are in pixels of the display the screen is on.
    assert_eq!(text_of(&rows[7 + 2]), "640");
}

#[test]
fn deleting_a_slice_lets_go_of_the_selection() {
    let (screen, status) = (screen(), status());
    let selection = Selection::default().pick_surface(&Surface::slice("a"), false, false);
    let rows = rows(&selection, &context(&screen, &status));
    let keys = rows
        .iter()
        .find(|row| matches!(&row.body, Body::Keys(keys) if keys.len() == 3))
        .unwrap();
    let Outcome::Edit(Request::Mapping { op, .. }, after) = keys.pressed(2) else {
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
        .find(|row| matches!(&row.body, Body::Keys(keys) if keys.len() == 1 && keys[0].text == Word::Key("vj.card.show")))
        .unwrap();
    let Outcome::Edit(Request::Mapping { op, .. }, _) = show.pressed(0) else {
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
    let Some(Body::Keys(keys)) = rows.iter().rev().find_map(|r| match &r.body {
        Body::Keys(keys) if keys.len() == 3 => Some(r.body.clone()),
        _ => None,
    }) else {
        panic!("no keys");
    };
    assert!(keys[1].disabled, "three points are the least");
    let keys_row = rows
        .iter()
        .rev()
        .find(|r| matches!(&r.body, Body::Keys(k) if k.len() == 3))
        .unwrap();
    let Outcome::Edit(Request::Mask { op, .. }, after) = keys_row.pressed(0) else {
        panic!("not an edit");
    };
    assert_eq!(
        op,
        MaskOp::AddPoint {
            id: "m".into(),
            after: 1
        }
    );
    assert_eq!(after, After::Points(vec![2]));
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
    assert_eq!(options.len(), 3);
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
