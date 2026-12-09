//! The words of the Advanced Output, on the testing backend (no display): every text the rows of the properties ask
//! for has its words in `ui/words.slint`, for a screen, a slice with each fill of its test card, and a mask. The window
//! itself is drawn by `xhape_ui::vj_editor` against the real output, which a test has none of.

use slint::ComponentHandle;
use xhape_app::video::{Display, ScreenStatus, VideoOutputStatus};
use xhape_app::vj_view::advanced::{
    Body, Context, Row, Selection, Surface, Switch, Tools, Word, rows,
};
use xhape_project::mapping::{CardMode, Size, VideoScreen};
use xhape_ui::{AdvancedOutputWindow, Words};

fn screen(id: &str) -> VideoScreen {
    serde_json::from_value(serde_json::json!({
        "id": id, "name": "Wall", "enabled": true,
        "slices": [{
            "id": "a", "name": "Slice 1",
            "input": { "x": 0.0, "y": 0.0, "width": 0.5, "height": 0.5 },
            "corners": [{"x":0.0,"y":0.0},{"x":0.5,"y":0.0},{"x":0.5,"y":0.5},{"x":0.0,"y":0.5}],
            "testCard": { "showLogo": true, "logo": "img" },
        }],
        "masks": [{ "id": "m", "name": "Mask 1", "points": [
            {"x":0.4,"y":0.4},{"x":0.9,"y":0.4},{"x":0.9,"y":0.9}] }],
    }))
    .unwrap()
}

fn status(chosen: Option<&str>, error: Option<&str>, missing: bool) -> VideoOutputStatus {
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
            chosen: chosen.map(Into::into),
            fullscreen: Some(true),
            open: error.is_none() && chosen.is_some(),
            missing,
            error: error.map(Into::into),
        }],
        decoding: Some("cpu".into()),
    }
}

fn words_of(row: &Row) -> Vec<&Word> {
    let mut found = vec![&row.label];
    found.extend(row.hint.as_ref());
    match &row.body {
        Body::Fact(word) => found.push(word),
        Body::Text { placeholder, .. } => found.extend(placeholder.as_ref()),
        Body::Select { options, .. } => found.extend(options),
        Body::Keys(keys) => found.extend(keys.iter().map(|k| &k.text)),
        Body::Multi { keys, summary } => {
            found.extend(keys.iter().map(|k| &k.text));
            found.push(summary);
        }
        Body::Menu { title, items } => {
            found.push(title);
            found.extend(items.iter().flatten().map(|k| &k.text));
        }
        _ => {}
    }
    found
}

#[test]
fn every_word_the_advanced_output_asks_for_should_have_its_text() {
    i_slint_backend_testing::init_no_event_loop();
    let window = AdvancedOutputWindow::new().unwrap();
    let words = window.global::<Words>();
    let say = |key: &str| words.invoke_label(key.into()).to_string();
    let many = |key: &str, values: &[String]| match values {
        [] => say(key),
        [a] => words
            .invoke_label1(key.into(), a.as_str().into())
            .to_string(),
        [a, b] => words
            .invoke_label2(key.into(), a.as_str().into(), b.as_str().into())
            .to_string(),
        [a, b, c, ..] => words
            .invoke_label3(
                key.into(),
                a.as_str().into(),
                b.as_str().into(),
                c.as_str().into(),
            )
            .to_string(),
    };
    let mut missing = std::collections::BTreeSet::new();
    let mut count = 0;
    let mut check = |screen: &VideoScreen, status: &VideoOutputStatus, selection: &Selection| {
        let ctx = Context {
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
        };
        for row in rows(selection, &ctx) {
            count += 1;
            for word in words_of(&row) {
                for (key, args) in word.keys() {
                    let values = vec!["x".to_owned(); args];
                    let text = if args == 0 {
                        say(key)
                    } else {
                        many(key, &values)
                    };
                    if text == key {
                        missing.insert(key.to_owned());
                    }
                }
                // The texts that take the words of another key ask for them too.
                let _ = word.text(&say, &many);
            }
        }
    };
    let slice = Selection::default().pick_surface(&Surface::slice("a"), false, false);
    let mask = Selection::default().pick_surface(&Surface::mask("m"), false, false);
    let many_picked = slice.pick_surface(&Surface::mask("m"), true, false);
    let mut custom = screen("s2");
    custom.slices[0].test_card.mode = CardMode::Custom;
    for status in [
        status(Some("d2"), None, false),
        status(None, None, false),
        status(Some("gone"), None, true),
        status(Some("d1"), Some("no GPU"), false),
    ] {
        for screen in [screen("s2"), screen("main"), custom.clone()] {
            for selection in [&Selection::default(), &slice, &mask, &many_picked] {
                check(&screen, &status, selection);
            }
        }
    }
    // The tools' menu of switches, in each state it can be in.
    let mut tools = Tools::default();
    for _ in 0..2 {
        let (rows, summary) = tools.view();
        for word in rows.iter().map(|(w, _)| w).chain([&summary]) {
            for (key, _) in word.keys() {
                if say(key) == key {
                    missing.insert(key.to_owned());
                }
            }
        }
        for switch in Switch::ALL {
            tools.flip(switch);
        }
    }
    assert!(count > 100, "{count} rows");
    assert!(
        missing.is_empty(),
        "no words in ui/words.slint for: {missing:#?}"
    );
}
