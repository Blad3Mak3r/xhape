//! The timeline of the cue editor drawn with the software renderer and no display: a real show opened through
//! `xhape_app`, its lanes and media worked out by `xhape_ui::timeline`. The shots go to `XHAPE_GALLERY_DIR`
//! (default `target/gallery`) as `c2-*.png`. The show comes from `XHAPE_SHOW` and the test is skipped without it.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, WindowAdapter};
use slint::platform::{PointerEventButton, WindowEvent};
use slint::{
    ComponentHandle, ModelRc, PhysicalSize, PlatformError, Rgb8Pixel, SharedString, VecModel,
};
use xhape_app::timeline_view::edit::Request;
use xhape_app::{App, Paths};
use xhape_ui::timeline::{Mods, TimelineView, media_of};
use xhape_ui::{EditorWindow, MenuEntry, MenuKind, TimelineData, Words};

thread_local! {
    static LAST: RefCell<Option<Rc<MinimalSoftwareWindow>>> = const { RefCell::new(None) };
}

struct Headless;

impl Platform for Headless {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        LAST.with(|last| *last.borrow_mut() = Some(window.clone()));
        Ok(window)
    }
}

fn shoot(window: &EditorWindow, width: u32, height: u32, name: &str) {
    let surface = LAST.with(|last| last.borrow().clone()).unwrap();
    surface.set_size(PhysicalSize::new(width, height));
    slint::platform::update_timers_and_animations();
    let mut pixels = vec![Rgb8Pixel::default(); (width * height) as usize];
    let drawn = surface.draw_if_needed(|renderer| {
        renderer.render(&mut pixels, width as usize);
    });
    // Nothing changed since the last shot of this name: it stays as it was.
    if !drawn {
        return;
    }
    let _ = window;
    let dir = std::env::var_os("XHAPE_GALLERY_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/gallery"));
    std::fs::create_dir_all(&dir).unwrap();
    let file = std::fs::File::create(dir.join(name)).unwrap();
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), width, height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    let bytes: Vec<u8> = pixels.iter().flat_map(|p| [p.r, p.g, p.b]).collect();
    encoder
        .write_header()
        .unwrap()
        .write_image_data(&bytes)
        .unwrap();
}

/// The project with the tempo of its songs, found as the editor finds it (derived from the audio, not an edit).
fn with_tempo(app: &App, project: &xhape_project::Project) -> xhape_project::Project {
    let mut project = project.clone();
    for asset in &mut project.assets {
        if asset.bpm.is_none() {
            asset.bpm = app
                .audio_detect_bpm(asset)
                .ok()
                .flatten()
                .map(|bpm| (bpm * 100.0).round() / 100.0);
        }
    }
    project
}

#[test]
fn the_timeline_of_a_show_should_draw() {
    let Some(show) = std::env::var_os("XHAPE_SHOW").map(PathBuf::from) else {
        return;
    };
    slint::platform::set_platform(Box::new(Headless)).unwrap();
    let scratch = std::env::temp_dir().join("xhape-timeline-test");
    let app = App::new(Paths {
        data: scratch.join("data"),
        logs: scratch.join("logs"),
        cache: scratch.join("cache"),
    });
    let state = app.project_open(show).unwrap();
    let media = media_of(&app, &state.project);
    let project = with_tempo(&app, &state.project);

    let window = EditorWindow::new().unwrap();
    window.show().unwrap();
    window.set_show_name(state.project.name.as_str().into());
    let say = |key: &str| {
        window
            .global::<Words>()
            .invoke_label(key.into())
            .to_string()
    };
    let mut view = TimelineView::default();
    view.attach(&window);
    view.set_media(media);
    view.load(&window, &project, &state.active, &say);
    window
        .global::<TimelineData>()
        .set_message(say("status.analysed").into());
    view.bar(&window, &state.project, &state.active, false, &say);
    // The first look, at the size of the React reference shot.
    shoot(&window, 1366, 768, "c2-timeline-100.png");
    let data = window.global::<TimelineData>();
    let (w, h) = (f64::from(data.get_view_w()), f64::from(data.get_view_h()));
    assert!(
        w > 400.0 && h > 100.0,
        "the clip area was laid out: {w} x {h}"
    );
    view.resize(&window, w, h);
    shoot(&window, 1366, 768, "c2-timeline-100.png");
    view.fit(&window);
    view.playhead(&window, 150, false, 0.0);
    shoot(&window, 1366, 768, "c2-timeline-fit.png");
    view.set_ruler_bars(&window, true);
    shoot(&window, 1366, 768, "c2-timeline-bars.png");
}

/// Editing with the pointer: a selection, a drag with the magnet, a box and the undo step of a move, on the same show.
#[test]
fn the_timeline_of_a_show_should_edit() {
    let Some(show) = std::env::var_os("XHAPE_SHOW").map(PathBuf::from) else {
        return;
    };
    slint::platform::set_platform(Box::new(Headless)).unwrap_or(());
    let scratch = std::env::temp_dir().join("xhape-timeline-edit-shots");
    let app = App::new(Paths {
        data: scratch.join("data"),
        logs: scratch.join("logs"),
        cache: scratch.join("cache"),
    });
    let state = app.project_open(show).unwrap();
    let window = EditorWindow::new().unwrap();
    window.show().unwrap();
    let say = |key: &str| {
        window
            .global::<Words>()
            .invoke_label(key.into())
            .to_string()
    };
    let say1 = |key: &str, value: &str| {
        window
            .global::<Words>()
            .invoke_label1(key.into(), value.into())
            .to_string()
    };
    let mut view = TimelineView::default();
    view.attach(&window);
    view.set_media(media_of(&app, &state.project));
    let project = with_tempo(&app, &state.project);
    view.load(&window, &project, &state.active, &say);
    view.bar(&window, &state.project, &state.active, false, &say);
    shoot(&window, 1366, 768, "c2-edit-warmup.png");
    let data = window.global::<TimelineData>();
    view.resize(
        &window,
        f64::from(data.get_view_w()),
        f64::from(data.get_view_h()),
    );
    view.set_zoom(&window, 1.6, 0.0);
    let panel = |view: &TimelineView| {
        let (rate, start) = (xhape_core::FrameRate::Fps25, 90_000);
        view.show_selection(
            &window,
            rate,
            start,
            &|n| say1("inspector.manySelected", &n.to_string()),
            &say("inspector.manyHint"),
        );
    };
    let none = Mods::default();

    // A click on the audio clip selects it; the panel names it.
    view.press(&window, 400.0, 60.0, none);
    assert!(view.release(&window).is_none(), "a click edits nothing");
    assert_eq!(view.selection().len(), 1);
    panel(&view);
    shoot(&window, 1366, 768, "c2-edit-selected.png");

    // Dragging a note of the notes lane shows where it lands, and the release asks for a move.
    let lane = view
        .lanes()
        .lanes
        .iter()
        .position(|l| l.name == "Stage manager")
        .unwrap();
    let y = view.lanes().lanes[lane].y + 20.0;
    view.press(&window, 300.0, y, none);
    view.pointer(&window, 380.0, y, true);
    shoot(&window, 1366, 768, "c2-edit-drag.png");
    let request = view.release(&window).expect("the drag moved the note");
    let Request::Move { ids, delta, .. } = &request else {
        panic!("a move, not {request:?}");
    };
    assert_eq!(
        (ids.len(), *delta),
        (1, 50),
        "80 px at 1.6 px a frame, Alt turning the magnet off"
    );
    let moved = app.timeline_edit(state.project.clone(), request).unwrap();
    view.load(&window, &moved.project, &moved.active, &say);
    assert_ne!(moved.project, state.project);

    // The left edge of the audio clip trims its start; Delete asks to remove what is selected.
    view.press(&window, 2.0, 60.0, none);
    view.pointer(&window, 160.0, 60.0, true);
    match view.release(&window) {
        Some(Request::Trim {
            video: false,
            end: false,
            frame: 100,
            ..
        }) => {}
        other => panic!("a trim of the start to frame 100, not {other:?}"),
    }
    assert!(matches!(
        view.delete_request(),
        Some(Request::Remove { ref ids, .. }) if ids.len() == 1
    ));

    // Ctrl+A picks everything, and a Shift click on a note takes a range.
    view.select_all(&window);
    assert!(view.selection().len() > 3);
    panel(&view);
    shoot(&window, 1366, 768, "c2-edit-all.png");
    view.deselect(&window);
    // A box from the empty end of the last lane up over the notes and MIDI lanes.
    let last = view.lanes().lanes.last().unwrap().y;
    view.press(&window, 700.0, last + 50.0, none);
    view.pointer(&window, 200.0, last - 100.0, false);
    shoot(&window, 1366, 768, "c2-edit-box.png");
    view.release(&window);
    assert!(!view.selection().is_empty());
}

/// The arrow keys nudge the selection, and the popups of Snap and Ripple list their rows.
#[test]
fn the_selection_should_nudge_and_the_options_should_open() {
    let Some(show) = std::env::var_os("XHAPE_SHOW").map(PathBuf::from) else {
        return;
    };
    slint::platform::set_platform(Box::new(Headless)).unwrap_or(());
    let scratch = std::env::temp_dir().join("xhape-timeline-nudge-shots");
    let app = App::new(Paths {
        data: scratch.join("data"),
        logs: scratch.join("logs"),
        cache: scratch.join("cache"),
    });
    let state = app.project_open(show).unwrap();
    let window = EditorWindow::new().unwrap();
    window.show().unwrap();
    let say = |key: &str| {
        window
            .global::<Words>()
            .invoke_label(key.into())
            .to_string()
    };
    let mut view = TimelineView::default();
    view.attach(&window);
    view.set_media(media_of(&app, &state.project));
    view.load(&window, &state.project, &state.active, &say);
    view.bar(&window, &state.project, &state.active, false, &say);
    assert!(view.nudge_request(1).is_none(), "nothing selected");
    view.set_zoom(&window, 1.6, 0.0);
    let lane = view
        .lanes()
        .lanes
        .iter()
        .position(|l| l.name == "Stage manager")
        .unwrap();
    let y = view.lanes().lanes[lane].y + 20.0;
    view.press(&window, 300.0, y, Mods::default());
    view.release(&window);
    match view.nudge_request(25) {
        Some(Request::Move { delta: 25, ids, .. }) => assert_eq!(ids.len(), 1),
        other => panic!("a move by 25 frames, not {other:?}"),
    }
    // Going back is stopped at the start of the timeline.
    match view.nudge_request(-1_000_000) {
        Some(Request::Move { delta, .. }) => assert!(delta > -1_000_000 && delta <= 0),
        None => {}
        other => panic!("a move, not {other:?}"),
    }
    view.set_grid_step(2);
    assert_eq!(view.grid_step(), 2);
    view.set_grid_step(0);

    // The chevrons open the drawn menus of the options: the rows come from the window's glue, so give them here.
    let data = window.global::<TimelineData>();
    let row = |label: &str, checked: bool, kind| MenuEntry {
        kind,
        label: label.into(),
        shortcut: SharedString::new(),
        checked,
        disabled: false,
        sub: ModelRc::default(),
    };
    data.set_snap_menu(ModelRc::new(VecModel::from(vec![
        row("Snap", true, MenuKind::Item),
        row("", false, MenuKind::Rule),
        row("Snap to", false, MenuKind::Heading),
        row("Grid", true, MenuKind::Item),
        row("Clips and notes", true, MenuKind::Item),
        row("Playhead", true, MenuKind::Item),
        row("Markers and regions", false, MenuKind::Item),
        row("", false, MenuKind::Rule),
        row("Grid step", false, MenuKind::Heading),
        row("Automatic (follows the zoom)", true, MenuKind::Item),
        row("Beat", false, MenuKind::Item),
    ])));
    shoot(&window, 1366, 768, "c2-menu-warmup.png");
    let surface = LAST.with(|last| last.borrow().clone()).unwrap();
    let click = |x: f32, y: f32| {
        let position = slint::LogicalPosition::new(x, y);
        surface.dispatch_event(WindowEvent::PointerMoved { position });
        surface.dispatch_event(WindowEvent::PointerPressed {
            position,
            button: PointerEventButton::Left,
        });
        surface.dispatch_event(WindowEvent::PointerReleased {
            position,
            button: PointerEventButton::Left,
        });
    };
    click(860.0, 159.0);
    shoot(&window, 1366, 768, "c2-menu-snap.png");
}
