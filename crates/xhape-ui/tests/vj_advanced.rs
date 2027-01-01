//! The words of the Advanced Output, on the testing backend (no display): every text the rows of the properties ask
//! for has its words in `ui/words.slint`, for a screen, a slice with each fill of its test card, and a mask. The window
//! itself is drawn by `xhape_ui::vj_editor` against the real output, which a test has none of.

use slint::ComponentHandle;
use xhape_app::video::{Display, ScreenStatus, VideoOutputStatus};
use xhape_app::vj_view::advanced::{Advanced, Body, Context, Row, Selection, Surface, Word, rows};
use xhape_project::mapping::{
    CardMode, Fixture, PixelMap, PixelOrder, PixelShape, SavedFixture, Size, VideoScreen,
};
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
            ndi: None,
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
    let shape = PixelShape {
        order: PixelOrder::White,
        before: vec![Default::default()],
        after: vec![Default::default()],
        ..PixelShape::default()
    };
    let library = [SavedFixture {
        name: "Bar".into(),
        shape: shape.clone(),
    }];
    let fixtures = [Fixture {
        id: "f".into(),
        name: "Bar".into(),
        shape,
    }];
    let mut missing = std::collections::BTreeSet::new();
    let mut count = 0;
    let mut check = |screen: &VideoScreen, status: &VideoOutputStatus, selection: &Selection| {
        let ctx = Context {
            vj: None,
            overlaps: true,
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
            screens: std::slice::from_ref(screen),
            fixtures: &fixtures,
            library: &library,
        };
        let mut all = rows(selection, &ctx);
        let mut ao = Advanced::default();
        ao.show_fixture("f");
        all.extend(ao.rows(&ctx));
        for row in all {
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
    // Two slices on the same LEDs, one with a fixture.
    let mut lit = screen("s2");
    let map = PixelMap {
        host: "node".into(),
        ..PixelMap::default()
    };
    lit.slices[0].pixels = Some(map.clone());
    let mut other = lit.slices[0].clone();
    other.id = "b".into();
    lit.slices.push(other);
    let mut linked = lit.clone();
    linked.slices[0].pixels = Some(PixelMap {
        fixture: Some("f".into()),
        ..map
    });
    let mut custom = screen("s2");
    custom.slices[0].test_card.mode = CardMode::Custom;
    for status in [
        status(Some("d2"), None, false),
        status(None, None, false),
        status(Some("gone"), None, true),
        status(Some("d1"), Some("no GPU"), false),
    ] {
        for screen in [
            screen("s2"),
            screen("main"),
            custom.clone(),
            lit.clone(),
            linked.clone(),
        ] {
            for selection in [&Selection::default(), &slice, &mask, &many_picked] {
                check(&screen, &status, selection);
            }
        }
    }
    assert!(count > 100, "{count} rows");
    assert!(
        missing.is_empty(),
        "no words in ui/words.slint for: {missing:#?}"
    );
}

#[test]
fn an_outlying_canvas_does_not_paint_or_take_presses_in_the_sidebars() {
    use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
    use slint::platform::{Platform, PointerEventButton, WindowAdapter, WindowEvent};
    use slint::{ModelRc, PhysicalSize, PlatformError, Rgb8Pixel, VecModel};
    use std::{cell::RefCell, rc::Rc};
    use xhape_ui::{AoBlock, AoData, AoShape};

    type Adapter = Rc<RefCell<Option<Rc<MinimalSoftwareWindow>>>>;
    struct Headless(Adapter);

    impl Platform for Headless {
        fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
            let surface = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
            *self.0.borrow_mut() = Some(surface.clone());
            Ok(surface)
        }
    }

    let adapter = Adapter::default();
    slint::platform::set_platform(Box::new(Headless(adapter.clone()))).unwrap();
    let window = AdvancedOutputWindow::new().unwrap();
    let surface = adapter.borrow().clone().unwrap();
    surface.set_size(PhysicalSize::new(1200, 760));
    window.show().unwrap();
    let data = window.global::<AoData>();
    // A zoomed and panned picture extends under both sidebars and the toolbar.
    data.set_picture_x(-400.0);
    data.set_picture_y(-180.0);
    data.set_picture_width(1500.0);
    data.set_picture_height(1100.0);

    let picture = || {
        slint::platform::update_timers_and_animations();
        let mut pixels = vec![Rgb8Pixel::default(); 1200 * 760];
        assert!(surface.draw_if_needed(|renderer| {
            renderer.render(&mut pixels, 1200);
        }));
        pixels
    };
    let measure = |baseline: &[Rgb8Pixel], after: &[Rgb8Pixel]| {
        for (x, y) in [(100, 300), (1110, 300), (600, 14)] {
            let pixel = y * 1200 + x;
            assert_eq!(baseline[pixel], after[pixel], "overlay at {x},{y}");
        }
        let center = 300 * 1200 + 600;
        assert_ne!(baseline[center], after[center], "overlay inside the canvas");
    };

    let baseline = picture();
    data.set_blocks(ModelRc::new(VecModel::from(vec![AoBlock {
        x: 0.02,
        y: 0.04,
        w: 0.84,
        h: 0.8,
        plain: true,
        selected: true,
        ..AoBlock::default()
    }])));
    measure(&baseline, &picture());

    data.set_blocks(ModelRc::default());
    data.set_shapes(ModelRc::new(VecModel::from(vec![AoShape {
        commands: "M -150 0 L 1700 80 L 1950 900 L -180 920 Z".into(),
        selected: true,
        ..AoShape::default()
    }])));
    measure(&baseline, &picture());

    let presses = Rc::new(RefCell::new(Vec::new()));
    let recorded = Rc::clone(&presses);
    data.on_canvas_down(move |_, _, _, middle| recorded.borrow_mut().push(middle));
    let releases = Rc::new(RefCell::new(Vec::new()));
    let recorded = Rc::clone(&releases);
    data.on_canvas_up(move |x, _, _, middle| recorded.borrow_mut().push((x, middle)));
    let pointer = |x, y, down, button| {
        let position = slint::LogicalPosition::new(x, y);
        surface.dispatch_event(WindowEvent::PointerMoved { position });
        surface.dispatch_event(if down {
            WindowEvent::PointerPressed { position, button }
        } else {
            WindowEvent::PointerReleased { position, button }
        });
    };
    for (x, y) in [(100.0, 300.0), (1110.0, 300.0), (600.0, 14.0)] {
        pointer(x, y, true, PointerEventButton::Left);
        pointer(x, y, false, PointerEventButton::Left);
    }
    assert!(presses.borrow().is_empty());
    assert!(releases.borrow().is_empty());

    pointer(600.0, 300.0, true, PointerEventButton::Middle);
    pointer(100.0, 300.0, false, PointerEventButton::Middle);
    assert_eq!(&*presses.borrow(), &[true]);
    assert!(matches!(releases.borrow().as_slice(), [(x, true)] if *x < 0.0));
}
