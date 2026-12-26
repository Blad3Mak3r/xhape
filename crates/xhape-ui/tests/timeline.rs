//! The timeline of the cue editor drawn with the software renderer and no display: a real show opened through
//! `xhape_app`, its lanes and media worked out by `xhape_ui::timeline`. The shots go to `XHAPE_GALLERY_DIR`
//! (default `target/gallery`) as `c2-*.png`. The show comes from `XHAPE_SHOW` and the test is skipped without it.

mod common;

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use slint::Model as _;
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, WindowAdapter};
use slint::platform::{PointerEventButton, WindowEvent};
use slint::{
    ComponentHandle, ModelRc, PhysicalSize, PlatformError, Rgb8Pixel, SharedString, VecModel,
};
use xhape_app::timeline_view::edit::Request;
use xhape_app::timeline_view::inspector::Live;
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
    common::feed_faceplate(&window, &state.project, &state.active);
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
    common::feed_faceplate(&window, &state.project, &state.active);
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
    common::feed_faceplate(&window, &state.project, &state.active);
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
        flag: Default::default(),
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

/// The rails: a marker is dragged and renamed, a region drawn, a loop and a tempo change picked for their popovers,
/// each edit asked of `xhape_app` and shown again, on the same show.
#[test]
fn the_rails_should_edit_the_marks_the_loops_and_the_tempo() {
    use xhape_project::MarksOp;
    let Some(show) = std::env::var_os("XHAPE_SHOW").map(PathBuf::from) else {
        return;
    };
    slint::platform::set_platform(Box::new(Headless)).unwrap_or(());
    let scratch = std::env::temp_dir().join("xhape-timeline-rails-shots");
    let app = App::new(Paths {
        data: scratch.join("data"),
        logs: scratch.join("logs"),
        cache: scratch.join("cache"),
    });
    let state = app.project_open(show).unwrap();
    let timeline = state.active.clone();
    let mut project = with_tempo(&app, &state.project);
    let edit = |project: &mut xhape_project::Project, request: Request| {
        *project = app.timeline_edit(project.clone(), request).unwrap().project;
    };
    let marks = |op| Request::Marks(op);
    edit(
        &mut project,
        marks(MarksOp::AddMarker {
            at: 100,
            label: "Marker".into(),
        }),
    );
    edit(
        &mut project,
        marks(MarksOp::AddRegion {
            start: 150,
            end: 450,
            label: "Region".into(),
        }),
    );
    edit(
        &mut project,
        Request::TempoChange {
            timeline: timeline.clone(),
            at: 600,
        },
    );
    edit(
        &mut project,
        Request::AddControl {
            timeline: timeline.clone(),
            at: 700,
            looped: true,
            name: "Loop".into(),
        },
    );
    edit(
        &mut project,
        Request::AddControl {
            timeline: timeline.clone(),
            at: 1000,
            looped: false,
            name: "Wait for GO".into(),
        },
    );
    let marker = project.timelines[0].markers[0].id.clone();
    let loop_id = project.timelines[0].controls[0].id.clone();
    let change = project.timelines[0].tempo_changes[0].id.clone();
    let change_at = project.timelines[0].tempo_changes[0].at;

    let window = EditorWindow::new().unwrap();
    window.show().unwrap();
    common::feed_faceplate(&window, &state.project, &state.active);
    let say = |key: &str| {
        window
            .global::<Words>()
            .invoke_label(key.into())
            .to_string()
    };
    let mut view = TimelineView::default();
    view.attach(&window);
    view.set_media(media_of(&app, &project));
    view.load(&window, &project, &timeline, &say);
    view.bar(&window, &project, &timeline, false, &say);
    shoot(&window, 1366, 768, "c2-rails-warmup.png");
    let data = window.global::<TimelineData>();
    view.resize(
        &window,
        f64::from(data.get_view_w()),
        f64::from(data.get_view_h()),
    );
    view.set_zoom(&window, 0.9, 0.0);
    let x = |frame: f64| frame * 0.9;

    // A marker dragged by its flag asks to move; Escape puts it back.
    view.rail_press(&window, 0, x(101.0), false);
    assert_eq!(view.picked_mark(), Some(marker.as_str()));
    view.rail_moved(&window, x(180.0), true);
    assert!(view.rail_cancel(&window));
    assert!(view.rail_released(&window, "Region").is_none());
    view.rail_press(&window, 0, x(101.0), false);
    view.rail_moved(&window, x(180.0), true);
    let moved = view.rail_released(&window, "Region");
    match &moved {
        Some(Request::Marks(MarksOp::MoveMarker { id, at })) => {
            assert_eq!((id, *at), (&marker, 180));
        }
        other => panic!("the marker moves, not {other:?}"),
    }
    edit(&mut project, moved.unwrap());
    view.load(&window, &project, &timeline, &say);

    // Dragging in the empty lane draws a region.
    view.rail_press(&window, 0, x(1100.0), true);
    view.rail_moved(&window, x(1300.0), true);
    match view.rail_released(&window, "Region") {
        Some(Request::Marks(MarksOp::AddRegion { start, end, label })) => {
            assert_eq!((start, end, label.as_str()), (1100, 1300, "Region"));
        }
        other => panic!("a region is added, not {other:?}"),
    }

    // The name of the marker typed over it.
    view.rail_double_click(&window, 0, x(181.0));
    shoot(&window, 1366, 768, "c2-rails-marker-edit.png");
    match view.rename_request(&window, "Chorus") {
        Some(Request::Marks(MarksOp::RenameMarker { name, .. })) => assert_eq!(name, "Chorus"),
        other => panic!("the marker is renamed, not {other:?}"),
    }

    // A loop picked opens its popover.
    view.rail_press(&window, 1, x(710.0), false);
    view.rail_released(&window, "Region");
    assert_eq!(view.picked_mark(), Some(loop_id.as_str()));
    assert_eq!(window.global::<TimelineData>().get_pop_kind(), 3);
    shoot(&window, 1366, 768, "c2-rails-loop.png");
    assert!(
        view.popover_picked(2, 1).is_some(),
        "a fixed number of turns"
    );
    assert!(view.popover_delete().is_some());

    // So does a tempo change, and a tempo out of range is refused.
    view.rail_press(&window, 0, x(change_at as f64) + 3.0, false);
    view.rail_released(&window, "Region");
    assert_eq!(view.picked_mark(), Some(change.as_str()));
    assert_eq!(window.global::<TimelineData>().get_pop_kind(), 1);
    assert_eq!(
        view.popover_typed(&window, 0, "5"),
        Err("tempo.bpm.invalid")
    );
    window.global::<TimelineData>().set_pop_invalid(false);
    shoot(&window, 1366, 768, "c2-rails-tempo.png");
    assert!(matches!(
        view.popover_typed(&window, 0, "133"),
        Ok(Some(Request::Marks(MarksOp::SetTempoAt { bpm, .. }))) if bpm == 133.0
    ));
}

/// The right-click menus of a clip and of the header area, the name of a tab typed over it, and the marks of the
/// rail that must not be drawn through each other, on the same show.
#[test]
fn the_menus_and_the_tabs_should_draw() {
    use xhape_app::timeline_view::context::{self, Spot};
    use xhape_app::timeline_view::rails::{Action, Item};
    use xhape_project::MarksOp;
    let Some(show) = std::env::var_os("XHAPE_SHOW").map(PathBuf::from) else {
        return;
    };
    slint::platform::set_platform(Box::new(Headless)).unwrap_or(());
    let scratch = std::env::temp_dir().join("xhape-timeline-menu-shots");
    let app = App::new(Paths {
        data: scratch.join("data"),
        logs: scratch.join("logs"),
        cache: scratch.join("cache"),
    });
    let state = app.project_open(show).unwrap();
    let mut project = with_tempo(&app, &state.project);
    let timeline = state.active.clone();
    // A region and a marker that begin at the same place, as in the shot that showed them over each other.
    for op in [
        MarksOp::AddRegion {
            start: 150,
            end: 450,
            label: "Region".into(),
        },
        MarksOp::AddMarker {
            at: 160,
            label: "Marker".into(),
        },
    ] {
        project = app
            .timeline_edit(project, Request::Marks(op))
            .unwrap()
            .project;
    }
    let window = EditorWindow::new().unwrap();
    window.show().unwrap();
    common::feed_faceplate(&window, &state.project, &state.active);
    let say = |key: &str| {
        window
            .global::<Words>()
            .invoke_label(key.into())
            .to_string()
    };
    let mut view = TimelineView::default();
    view.attach(&window);
    view.set_media(media_of(&app, &project));
    view.load(&window, &project, &timeline, &say);
    view.bar(&window, &project, &timeline, false, &say);
    shoot(&window, 1366, 768, "c2-menu-warmup2.png");
    let data = window.global::<TimelineData>();
    view.resize(
        &window,
        f64::from(data.get_view_w()),
        f64::from(data.get_view_h()),
    );
    view.set_zoom(&window, 0.9, 0.0);
    shoot(&window, 1366, 768, "c2-marks-overlap.png");

    // What a right click asks: the spot under the pointer, and the rows of its menu.
    let keys = xhape_ui::editor::Keys::default();
    let show = |items: &[Item]| {
        let mut actions: Vec<Action> = Vec::new();
        let rows = xhape_ui::editor::rail_rows(items, &mut actions);
        window
            .global::<TimelineData>()
            .set_rail_menu(xhape_ui::editor::entries(&rows, &keys, &say));
    };
    let surface = LAST.with(|last| last.borrow().clone()).unwrap();
    let right_click = |x: f32, y: f32| {
        let position = slint::LogicalPosition::new(x, y);
        surface.dispatch_event(WindowEvent::PointerMoved { position });
        surface.dispatch_event(WindowEvent::PointerPressed {
            position,
            button: PointerEventButton::Right,
        });
        surface.dispatch_event(WindowEvent::PointerReleased {
            position,
            button: PointerEventButton::Right,
        });
    };
    let clip = view.context_spot(&window, 2, (400.0, 60.0), 0);
    assert!(
        matches!(&clip, Spot::Item { kind, .. } if *kind == xhape_app::timeline_view::lanes::Kind::Audio),
        "the audio clip, not {clip:?}"
    );
    assert_eq!(
        view.selection().len(),
        1,
        "the right click selected the clip"
    );
    let rows = context::menu(&clip, Default::default());
    assert!(rows.len() > 6);
    show(&rows);
    right_click(600.0, 330.0);
    shoot(&window, 1366, 768, "c2-menu-clip.png");

    let header = view.context_spot(&window, 3, (60.0, 20.0), 0);
    assert!(matches!(header, Spot::Header { .. }), "{header:?}");
    let below = view.context_spot(&window, 3, (60.0, 100_000.0), 0);
    assert_eq!(below, Spot::Tracks { playhead: 0 });
    show(&context::menu(&below, Default::default()));
    // The first click closes the menu of the clip.
    right_click(100.0, 720.0);
    right_click(100.0, 720.0);
    shoot(&window, 1366, 768, "c2-menu-header.png");
    // A click outside closes the menu.
    right_click(1200.0, 500.0);

    // A name typed over a track, and a tab being dragged, are worked out here and drawn by the window.
    let track = view.track_id(0).unwrap().to_owned();
    assert_eq!(
        view.header_name_at(100.0, 10.0).as_deref(),
        Some(track.as_str())
    );
    assert_eq!(
        view.header_name_at(10.0, 10.0),
        None,
        "the icon is not the name"
    );
    assert!(
        view.add_spot(300.0, 60.0).is_none(),
        "an audio lane holds clips"
    );
    let notes = view
        .lanes()
        .lanes
        .iter()
        .find(|l| l.name == "Stage manager")
        .unwrap()
        .y;
    assert!(matches!(
        view.add_spot(5.0, notes + 40.0),
        Some((xhape_app::timeline_view::lanes::Kind::Notes, _, _))
    ));
    assert_eq!(view.drag_tab(&window, 0, 200.0, 2), 1);
    assert_eq!(view.drag_tab(&window, 0, 10.0, 2), 0);
    view.drop_tab(&window);
    let id = project.timelines[0].id.clone();
    view.rename_tab(&window, 0, &id, &project.timelines[0].name);
    shoot(&window, 1366, 768, "c2-tabs-rename.png");
    match view.rename_request(&window, " Encore ") {
        Some(Request::RenameTimeline { name, .. }) => assert_eq!(name, "Encore"),
        other => panic!("the timeline is renamed, not {other:?}"),
    }
    view.rename_track(&window, &track);
    assert!(matches!(
        view.rename_request(&window, "Mix"),
        Some(Request::RenameTrack { .. })
    ));
    assert!(
        view.rename_request(&window, "Mix").is_none(),
        "the field is gone"
    );

    // The SELECTION panel says what a picked mark is.
    view.rail_press(&window, 0, 160.0 * 0.9 + 2.0, true);
    view.rail_released(&window, "Region");
    view.show_selection(
        &window,
        xhape_core::FrameRate::Fps25,
        90_000,
        &|n| n.to_string(),
        "",
    );
    assert_eq!(data.get_selection_title(), "Marker 1");
    assert!(!data.get_selection_detail().is_empty());
}

/// The blocks of the clips (C3): the envelope with its points, an offline clip, a DMX scene
/// with its fade and a voice order, then the pointer taking the handles and the points.
#[test]
fn the_blocks_of_the_clips_should_draw_and_their_handles_should_edit() {
    use xhape_app::timeline_view::edit::NewTrack;
    use xhape_app::timeline_view::lanes::Kind;
    use xhape_project::{CueTrackKind, EnvCurve, EnvPoint, TrackKind, VoiceOrder};
    let Some(show) = std::env::var_os("XHAPE_SHOW").map(PathBuf::from) else {
        return;
    };
    slint::platform::set_platform(Box::new(Headless)).unwrap_or(());
    let scratch = std::env::temp_dir().join("xhape-timeline-blocks-shots");
    let app = App::new(Paths {
        data: scratch.join("data"),
        logs: scratch.join("logs"),
        cache: scratch.join("cache"),
    });
    let state = app.project_open(show).unwrap();
    // A DMX scene that fades for three seconds and a voice order, on tracks of their own.
    let mut project = state.project.clone();
    let add = |project: &xhape_project::Project, request: Request| {
        app.timeline_edit(project.clone(), request).unwrap().project
    };
    project = add(
        &project,
        Request::AddEvent {
            kind: CueTrackKind::Dmx,
            track: None,
            at: 200,
            name: "DMX".into(),
        },
    );
    project = add(
        &project,
        Request::AddTrack {
            kind: NewTrack::Voice,
            name: "Voice".into(),
        },
    );
    let voice = project.timelines[0]
        .tracks
        .iter()
        .find(|t| matches!(t.kind, TrackKind::Operator { .. }))
        .unwrap()
        .id
        .clone();
    project = add(
        &project,
        Request::AddOrder {
            track: voice,
            at: 300,
        },
    );
    // The first song: an envelope of three points.
    let timeline = &mut project.timelines[0];
    let mut clip_id = String::new();
    for track in &mut timeline.tracks {
        match &mut track.kind {
            TrackKind::Dmx { scenes, .. } => {
                scenes[0].fade = 75;
                scenes[0].name = "Warm wash".into();
            }
            TrackKind::Operator { orders, .. } => {
                let order: &mut VoiceOrder = &mut orders[0];
                order.dialogue = "Ladies and gentlemen, please welcome the band".into();
            }
            TrackKind::Audio { clips } if clip_id.is_empty() => {
                let clip = &mut clips[0];
                clip.length = Some(400);
                clip.envelope = vec![
                    EnvPoint {
                        at: 60_000,
                        gain_db: 0.0,
                        curve: EnvCurve::Smooth,
                    },
                    EnvPoint {
                        at: 200_000,
                        gain_db: -18.0,
                        curve: EnvCurve::Linear,
                    },
                    EnvPoint {
                        at: 330_000,
                        gain_db: -3.0,
                        curve: EnvCurve::Linear,
                    },
                ];
                clip_id = clip.id.clone();
            }
            _ => {}
        }
    }

    let window = EditorWindow::new().unwrap();
    window.show().unwrap();
    common::feed_faceplate(&window, &state.project, &state.active);
    let say = |key: &str| {
        window
            .global::<Words>()
            .invoke_label(key.into())
            .to_string()
    };
    let mut view = TimelineView::default();
    view.attach(&window);
    let mut media = media_of(&app, &state.project);
    // The second song is not found: it is offline, never an error.
    let offline = project.assets.get(1).map(|a| a.id.clone());
    if let Some(id) = &offline {
        media.audio.insert(
            id.clone(),
            xhape_app::timeline_view::lanes::AudioMedia {
                offline: true,
                ..Default::default()
            },
        );
    }
    view.set_media(media);
    view.load(&window, &project, &state.active, &say);
    view.bar(&window, &project, &state.active, false, &say);
    let data = window.global::<TimelineData>();
    view.resize(
        &window,
        f64::from(data.get_view_w()),
        f64::from(data.get_view_h()),
    );
    view.set_zoom(&window, 1.6, 0.0);
    let none = Mods::default();
    let (lane, index) = view.lanes().index[&clip_id];
    let (top, start) = {
        let l = &view.lanes().lanes[lane];
        (l.y + 6.0, l.items[index].start * 1.6)
    };
    let at = |frames: f64| start + frames * 1.6;

    // Selecting the clip shows its handles and the points of its envelope.
    view.press(&window, at(150.0), top + 60.0, none);
    assert!(view.release(&window).is_none());
    assert_eq!(view.selection(), [clip_id.clone()]);
    shoot(&window, 1366, 768, "c3-envelope.png");

    let g = xhape_app::timeline_view::blocks::Geometry {
        width: 640.0,
        height: view.lanes().lanes[lane].h - 12.0,
        px: 1.6,
        offset: 0.0,
    };
    let strip = xhape_app::timeline_view::blocks::CurveStrip {
        of: xhape_project::ClipCurve::Volume,
        top: 0.0,
        g,
    };
    // The end of the line, at 0 dB, dragged to frame 80 asks for a fade that ends there, and shows it meanwhile.
    let begin = view.lanes().lanes[lane].items[index].start;
    view.press(&window, start + 10.0, top + strip.y(0.0), none);
    view.pointer(&window, at(80.0), top + 4.0, true);
    let points = &view.lanes().lanes[lane].items[index].envelope;
    assert_eq!((points[0].at, points[0].value), (0, -60.0));
    assert_eq!((points[1].at, points[2].at), (80_000, 200_000));
    shoot(&window, 1366, 768, "c3-fade-drag.png");
    match view.release(&window) {
        Some(Request::Fade {
            out: false,
            video: false,
            frame,
            ..
        }) => assert_eq!(frame, begin as u64 + 80),
        other => panic!("a fade in to frame 80, not {other:?}"),
    }
    view.load(&window, &project, &state.active, &say);
    // The other end, at -3 dB; dropped on the edge it asks for nothing.
    let last = start + 630.0;
    view.press(&window, last, top + strip.y(-3.0), none);
    view.pointer(&window, at(350.0), top + 4.0, true);
    view.pointer(&window, at(400.0), top + 4.0, true);
    assert!(view.release(&window).is_none());
    view.press(&window, last, top + strip.y(-3.0), none);
    view.pointer(&window, at(350.0), top + 4.0, true);
    assert!(matches!(
        view.release(&window),
        Some(Request::Fade { out: true, .. })
    ));
    view.load(&window, &project, &state.active, &say);
    // The point at 200 frames and -18 dB (a third of the way up the fader) moves, and the magnet keeps whole frames.
    let y18 = strip.y(-18.0);
    view.press(&window, at(200.0), top + y18, none);
    view.pointer(&window, at(220.0), top + y18 - 10.0, true);
    shoot(&window, 1366, 768, "c3-point-drag.png");
    let said = || window.global::<TimelineData>().get_value_text();
    assert!(said().ends_with(" dB"), "{}", said());
    match view.release(&window) {
        Some(Request::EnvelopeMove {
            index: 1,
            at,
            value,
            ..
        }) => {
            assert_eq!(at, 220_000);
            assert!(value > -18.0);
        }
        other => panic!("the second point moved, not {other:?}"),
    }
    // The window reloads the lanes from the project after an edit.
    view.load(&window, &project, &state.active, &say);
    // Escape puts a dragged point back.
    view.press(&window, at(200.0), top + y18, none);
    view.pointer(&window, at(250.0), top + y18, true);
    assert!(view.lane_cancel(&window));
    assert!(said().is_empty());
    assert_eq!(
        view.lanes().lanes[lane].items[index].envelope[1].at,
        200_000
    );
    use xhape_app::timeline_view::context;
    // The menu of the point types its value, with or without the unit.
    let spot = view.context_spot(&window, 2, (at(200.0), top + y18), 0);
    assert!(
        matches!(spot, context::Spot::Point { index: 1, .. }),
        "{spot:?}"
    );
    for (typed, value) in [("-6,5 dB", Some(-6.5)), ("loud", None)] {
        view.type_point(&window, &clip_id, xhape_project::ClipCurve::Volume, 1);
        let data = window.global::<TimelineData>();
        assert_eq!(data.get_rename_text(), "-18.0 dB");
        let to = match view.rename_request(&window, typed) {
            Some(Request::EnvelopeMove { at, value, .. }) => {
                assert_eq!(at, 200_000);
                Some(value)
            }
            _ => None,
        };
        assert_eq!(to, value);
        assert!(!data.get_rename_on());
    }
    // The keys act on the point chosen, and on the clip again once it is let go.
    let moved = |request| match request {
        Some(Some(Request::EnvelopeMove { at, value, .. })) => (at, value),
        other => panic!("the point moves, not {other:?}"),
    };
    assert_eq!(moved(view.nudge_point(25, 0)), (225_000, -18.0));
    assert_eq!(moved(view.nudge_point(0, -1)), (200_000, -19.0));
    assert!(matches!(
        view.delete_point_request(),
        Some(Request::EnvelopeRemove { index: 1, .. })
    ));
    assert!(view.nudge_point(1, 0).is_none(), "no point is chosen");
    view.press(&window, at(200.0), top + y18, none);
    assert!(view.release(&window).is_none());
    assert!(view.nudge_point(1, 0).is_some());
    view.press(&window, at(370.0), top + 80.0, none);
    assert!(view.release(&window).is_none());
    assert!(
        view.delete_point_request().is_none(),
        "the clip was pressed"
    );
    // Pressing the point shows the handles that bend the line on both sides of it; a straight one has them on its thirds.
    view.press(&window, at(200.0), top + y18, none);
    assert!(view.release(&window).is_none());
    let third = 200.0 + 130.0 / 3.0;
    let height = y18 + (strip.y(-3.0) - y18) / 3.0;
    view.press(&window, at(third), top + height, none);
    view.pointer(&window, at(third), top + height + 20.0, true);
    shoot(&window, 1366, 768, "c3-bend-drag.png");
    match view.release(&window) {
        Some(Request::EnvelopeCurve {
            index: 1,
            curve: EnvCurve::Bezier(bezier),
            ..
        }) => assert!((bezier.x1 - 1.0 / 3.0).abs() < 1e-6 && bezier.y1 < 0.0),
        other => panic!("the stretch after the second point bent, not {other:?}"),
    }
    view.load(&window, &project, &state.active, &say);
    assert!(matches!(
        view.envelope_request(at(third), top + height),
        Some(Request::EnvelopeCurve {
            index: 1,
            curve: EnvCurve::Linear,
            ..
        })
    ));
    // A double click on a point removes it, and on the body of the selected clip adds one there.
    assert!(matches!(
        view.envelope_request(at(200.0), top + y18),
        Some(Request::EnvelopeRemove { index: 1, .. })
    ));
    match view.envelope_request(at(120.0), top + 14.0) {
        Some(Request::EnvelopeAdd { at, value, .. }) => {
            assert_eq!(at % 1000, 0, "the magnet keeps whole frames: {at}");
            assert!((100_000..140_000).contains(&at), "near the click: {at}");
            assert!(value > 0.0, "14 px from the top is above 0 dB: {value}");
        }
        other => panic!("a point added, not {other:?}"),
    }
    // The edits go through the backend.
    let faded = app
        .timeline_edit(
            project.clone(),
            Request::Fade {
                id: clip_id.clone(),
                video: false,
                of: xhape_project::ClipCurve::Volume,
                out: false,
                frame: begin as u64 + 80,
            },
        )
        .unwrap();
    let TrackKind::Audio { clips } = &faded
        .project
        .timelines[0]
        .tracks
        .iter()
        .find(|t| matches!(&t.kind, TrackKind::Audio { clips } if clips.iter().any(|c| c.id == clip_id)))
        .unwrap()
        .kind
    else {
        unreachable!()
    };
    let clip = clips.iter().find(|c| c.id == clip_id).unwrap();
    assert_eq!((clip.envelope[0].at, clip.envelope[1].at), (0, 80_000));
    let removed = app
        .timeline_edit(
            project.clone(),
            Request::EnvelopeRemove {
                id: clip_id.clone(),
                of: xhape_project::ClipCurve::Volume,
                index: 1,
            },
        )
        .unwrap();
    assert_ne!(removed.project, project);
    // The lanes of the other kinds, and the clips with no picture below the level of detail.
    assert!(view.lanes().lanes.iter().any(|l| l.kind == Kind::Dmx));
    view.deselect(&window);
    view.load(&window, &project, &state.active, &say);
    // The lanes under the songs: the DMX scene with its fade bar, and the voice order.
    let dmx = view
        .lanes()
        .lanes
        .iter()
        .find(|l| l.kind == Kind::Dmx)
        .unwrap()
        .y;
    view.scroll_to(&window, 0.0, dmx - 40.0);
    shoot(&window, 1366, 768, "c3-dmx-voice.png");
    // A clip whose song is offline keeps its name over bands and shows no picture.
    if let Some(timeline) = project.timelines.iter().find(|t| {
        t.tracks.iter().any(|track| {
            matches!(&track.kind, TrackKind::Audio { clips }
                if clips.iter().any(|c| Some(&c.asset) == offline.as_ref()))
        })
    }) {
        view.load(&window, &project, &timeline.id, &say);
        assert!(
            view.lanes()
                .lanes
                .iter()
                .flat_map(|l| &l.items)
                .any(|item| item.offline)
        );
        shoot(&window, 1366, 768, "c3-offline-clip.png");
    }
}

/// The SELECTION panel: the rows of a clip, a note, an OSC event, a track with its output picker, a marker (which
/// has no rows) and nothing, on the same show. The shots go to `c4-*.png`.
#[test]
fn the_inspector_should_list_what_is_selected() {
    use xhape_project::MarksOp;
    let Some(show) = std::env::var_os("XHAPE_SHOW").map(PathBuf::from) else {
        return;
    };
    slint::platform::set_platform(Box::new(Headless)).unwrap_or(());
    let scratch = std::env::temp_dir().join("xhape-inspector-shots");
    let app = App::new(Paths {
        data: scratch.join("data"),
        logs: scratch.join("logs"),
        cache: scratch.join("cache"),
    });
    let state = app.project_open(show).unwrap();
    let timeline = state.active.clone();
    let mut project = with_tempo(&app, &state.project);
    project = app
        .timeline_edit(
            project,
            Request::Marks(MarksOp::AddMarker {
                at: 100,
                label: "Marker".into(),
            }),
        )
        .unwrap()
        .project;
    let window = EditorWindow::new().unwrap();
    window.show().unwrap();
    common::feed_faceplate(&window, &state.project, &state.active);
    let say_with = |key: &str, values: &[&str]| {
        let words = window.global::<Words>();
        match values {
            [] => words.invoke_label(key.into()).to_string(),
            [one] => words.invoke_label1(key.into(), (*one).into()).to_string(),
            [one, two, ..] => words
                .invoke_label2(key.into(), (*one).into(), (*two).into())
                .to_string(),
        }
    };
    let say = |key: &str| say_with(key, &[]);
    let mut view = TimelineView::default();
    view.attach(&window);
    view.set_media(media_of(&app, &project));
    view.load(&window, &project, &timeline, &say);
    view.bar(&window, &project, &timeline, false, &say);
    shoot(&window, 1366, 768, "c4-warmup.png");
    let data = window.global::<TimelineData>();
    view.resize(
        &window,
        f64::from(data.get_view_w()),
        f64::from(data.get_view_h()),
    );
    view.set_zoom(&window, 1.6, 0.0);
    let (rate, start) = {
        let t = project.timeline(&timeline).unwrap();
        (t.timecode.frame_rate, t.timecode.start)
    };
    let show = |view: &mut TimelineView| {
        view.show_selection(
            &window,
            rate,
            start,
            &|n| say_with("inspector.manySelected", &[&n.to_string()]),
            &say("inspector.manyHint"),
        );
        view.show_inspector(
            &window,
            &project,
            &timeline,
            Live::default(),
            &say_with,
            false,
        );
    };
    let first = |view: &TimelineView, kind: xhape_app::timeline_view::lanes::Kind| {
        view.lanes()
            .lanes
            .iter()
            .find(|l| l.kind == kind)
            .and_then(|l| l.items.first().map(|i| i.id.clone()))
    };
    use xhape_app::timeline_view::lanes::Kind;

    show(&mut view);
    shoot(&window, 1366, 768, "c4-inspector-nothing.png");

    let clip = first(&view, Kind::Audio).expect("an audio clip");
    view.set_selection(&window, vec![clip.clone()]);
    show(&mut view);
    assert!(
        data.get_inspector().row_count() > 8,
        "the clip lists its fields"
    );
    shoot(&window, 1366, 768, "c4-inspector-clip.png");

    let note = first(&view, Kind::Notes).expect("a note");
    view.set_selection(&window, vec![note]);
    show(&mut view);
    shoot(&window, 1366, 768, "c4-inspector-note.png");

    let osc = first(&view, Kind::Osc).expect("an OSC event");
    view.set_selection(&window, vec![osc]);
    show(&mut view);
    shoot(&window, 1366, 768, "c4-inspector-osc.png");

    // A marker has the summary, not rows.
    view.deselect(&window);
    for x in (0..900).step_by(2) {
        view.rail_press(&window, 0, f64::from(x), false);
        if view.picked_mark().is_some() {
            break;
        }
    }
    assert!(view.picked_mark().is_some(), "the marker was picked");
    view.rail_released(&window, "Marker");
    show(&mut view);
    assert_eq!(data.get_inspector().row_count(), 0);
    shoot(&window, 1366, 768, "c4-inspector-marker.png");

    // The output button of a header selects its track; the panel then lists the picker, which opens on a click.
    view.drop_mark(&window);
    let track = view.track_at(0).unwrap();
    view.select_track(&window, Some(&track));
    show(&mut view);
    shoot(&window, 1366, 768, "c4-inspector-track.png");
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
    click(1233.0, 340.0);
    shoot(&window, 1366, 768, "c4-routing-picker.png");

    // What the panel reads from the application: the voice orders, the MIDI ports, the media, the HAP conversion.
    view.deselect(&window);
    // The summer tour has no lighting or voice, so a scene with channels and an order with a line are added to it.
    let edit = |project: xhape_project::Project, request| {
        app.timeline_edit(project, request).unwrap().project
    };
    let mut project = edit(
        project.clone(),
        Request::AddEvent {
            kind: xhape_project::CueTrackKind::Dmx,
            track: None,
            at: 250,
            name: "Lights".into(),
        },
    );
    project = edit(
        project,
        Request::AddTrack {
            kind: xhape_app::timeline_view::edit::NewTrack::Voice,
            name: "Voice".into(),
        },
    );
    let (scene, voice) = {
        let tracks = &project.timeline(&timeline).unwrap().tracks;
        let scene = tracks.iter().find_map(|t| match &t.kind {
            xhape_project::TrackKind::Dmx { scenes, .. } => scenes.first().map(|s| s.id.clone()),
            _ => None,
        });
        let voice = tracks
            .iter()
            .find(|t| matches!(t.kind, xhape_project::TrackKind::Operator { .. }))
            .map(|t| t.id.clone());
        (scene.expect("a scene"), voice.expect("a voice track"))
    };
    for _ in 0..3 {
        project = edit(
            project,
            Request::Dmx(xhape_project::DmxOp::AddChannel { id: scene.clone() }),
        );
    }
    project = edit(
        project,
        Request::AddOrder {
            track: voice,
            at: 400,
        },
    );
    let order = project
        .timeline(&timeline)
        .unwrap()
        .tracks
        .iter()
        .find_map(|t| match &t.kind {
            xhape_project::TrackKind::Operator { orders, .. } => {
                orders.first().map(|o| o.id.clone())
            }
            _ => None,
        })
        .expect("an order");
    project = edit(
        project,
        Request::Operator(xhape_project::OperatorOp::EditOrder {
            id: order,
            dialogue: Some("Ladies and gentlemen, the show will begin in five minutes.".into()),
            at: None,
            alignment: None,
        }),
    );
    view.load(&window, &project, &timeline, &say);
    let codecs = view.codecs();
    let live = |project: &xhape_project::Project| Live {
        views: app.operator_views(project.clone()).unwrap_or_default(),
        stopped: true,
        ports: vec!["IAC Driver Bus 1".into(), "USB MIDI 2x2".into()],
        media: app.media_list(project).items,
        codecs: codecs.clone(),
        hap: true,
        ..Live::default()
    };
    let show_live = |view: &mut TimelineView, project: &xhape_project::Project, live: Live| {
        view.show_inspector(&window, project, &timeline, live, &say_with, false);
    };
    let mut seen = 0;
    for (kind, name) in [
        (Kind::Dmx, "c4-dmx.png"),
        (Kind::Voice, "c4-voice.png"),
        (Kind::Midi, "c4-midi-port.png"),
    ] {
        if let Some(item) = first(&view, kind) {
            view.set_selection(&window, vec![item]);
            let now = live(&project);
            show_live(&mut view, &project, now);
            shoot(&window, 1366, 768, name);
            // The whole panel, which scrolls in the real window.
            shoot(&window, 1366, 1500, &name.replace(".png", "-tall.png"));
            shoot(&window, 1366, 768, name);
            seen += 1;
        }
    }
    assert!(seen > 0, "the show has a DMX, voice or MIDI lane");
    // A song whose file is gone shows its path, that it is offline and the button that relinks it.
    let mut gone = project.clone();
    for asset in &mut gone.assets {
        asset.link = Some(xhape_project::MediaLink {
            path: "/missing/folder/song.wav".into(),
            relative: None,
        });
    }
    let clip = first(&view, Kind::Audio).expect("an audio clip");
    view.set_selection(&window, vec![clip]);
    let now = live(&gone);
    assert!(
        now.media
            .iter()
            .any(|m| m.state == xhape_project::media::MediaState::Offline),
        "the song is offline"
    );
    show_live(&mut view, &gone, now);
    shoot(&window, 1366, 768, "c4-media-offline.png");
}

/// R3 does not require the sample show or an audio device.
#[test]
fn microphone_meter_updates_without_replacing_the_take_controls() {
    use xhape_app::timeline_view::inspector::{Job, Outcome, Take, Takes};
    use xhape_ui::timeline::Used;
    slint::platform::set_platform(Box::new(Headless)).unwrap_or(());
    let project = xhape_project::Project::new("Voice", xhape_core::FrameRate::Fps25);
    let active = &project.timelines[0].id;
    let window = EditorWindow::new().unwrap();
    window.show().unwrap();
    common::feed_faceplate(&window, &project, active);
    let say = |key: &str, values: &[&str]| {
        let words = window.global::<Words>();
        match values {
            [one] => words.invoke_label1(key.into(), (*one).into()).to_string(),
            _ => words.invoke_label(key.into()).to_string(),
        }
    };
    let mut view = TimelineView::default();
    view.attach(&window);
    view.load(&window, &project, active, &|key| say(key, &[]));
    let live = Live {
        stopped: true,
        takes: Some(Takes::Recording {
            duration: "0.0".into(),
            peak: 0.,
        }),
        ..Live::default()
    };
    view.show_inspector(&window, &project, active, live, &say, false);
    view.recording_level(Takes::meter("3.2", 0.65, &say));
    let rows = window.global::<TimelineData>().get_inspector();
    assert!(
        rows.iter()
            .any(|r| r.key == "elapsed" && r.value.contains("3.2"))
    );
    assert!(rows.iter().any(|r| r.key == "peak" && r.current == 65));
    assert_eq!(
        view.inspect("stop", Used::Press(false), &say),
        Outcome::Run(Job::Take(Take::Stop))
    );
    shoot(&window, 1366, 768, "r3-recording.png");
    let review = Live {
        stopped: true,
        takes: Some(Takes::Review("take".into())),
        ..Live::default()
    };
    view.show_inspector(&window, &project, active, review, &say, false);
    assert_eq!(
        view.inspect("stop", Used::Press(false), &say),
        Outcome::Nothing
    );
    shoot(&window, 1366, 768, "r3-review.png");
}

/// The magnet pulls a dragged note onto the end of another one when the drag ends within its reach.
#[test]
fn a_dragged_note_should_snap_onto_another_one() {
    use xhape_project::{Note, Track, TrackKind};
    slint::platform::set_platform(Box::new(Headless)).unwrap_or(());
    let scratch = std::env::temp_dir().join("xhape-timeline-snap");
    let app = App::new(Paths {
        data: scratch.join("data"),
        logs: scratch.join("logs"),
        cache: scratch.join("cache"),
    });
    let state = app
        .project_new("Snap".into(), xhape_core::FrameRate::Fps25, None)
        .unwrap();
    let mut project = state.project.clone();
    let note = |id: &str, at: u64| Note {
        id: id.into(),
        at,
        length: Some(50),
        text: id.into(),
    };
    project.timelines[0].tracks.push(Track {
        audio_output: Default::default(),
        collapsed: false,
        solo: false,
        locked: false,
        id: "t1".into(),
        name: "Notes".into(),
        muted: false,
        gain_db: None,
        color: None,
        kind: TrackKind::Notes {
            notes: vec![note("n1", 100), note("n2", 400)],
        },
    });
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
    view.load(&window, &project, &state.active, &say);
    view.bar(&window, &project, &state.active, false, &say);
    let data = window.global::<TimelineData>();
    view.resize(&window, f64::from(data.get_view_w()).max(1500.0), 600.0);
    view.set_zoom(&window, 1.6, 0.0);
    let y = view.lanes().lanes[0].y + 20.0;
    // n1 spans 100..150; drag it so it starts at 253 (n2 ends at 450 / starts at 400): head at 253 is far; tail 303.
    // Put the tail 3 frames from n2's start (400): start at 347.
    let x0 = 100.0 * 1.6 + 10.0;
    view.press(&window, x0, y, Mods::default());
    view.pointer(&window, x0 + 248.0 * 1.6, y, false);
    let request = view.release(&window).expect("moved");
    let Request::Move { delta, .. } = request else {
        panic!("a move")
    };
    assert_eq!(delta, 250, "snapped: tail 400 -> start 350");
    // The ruler seeks and hovers through the same magnet; Alt turns it off.
    assert_eq!(view.snapped_frame_at(398.0 * 1.6, false), 400);
    assert_eq!(view.snapped_frame_at(398.0 * 1.6, true), 398);
}

#[test]
fn a_voice_order_drags_alone_and_stops_at_the_origin() {
    use xhape_app::timeline_view::edit::NewTrack;
    use xhape_project::{OperatorOp, TrackKind};

    slint::platform::set_platform(Box::new(Headless)).unwrap_or(());
    let scratch = std::env::temp_dir().join("xhape-voice-drag");
    let app = App::new(Paths {
        data: scratch.join("data"),
        logs: scratch.join("logs"),
        cache: scratch.join("cache"),
    });
    let state = app
        .project_new("Voice".into(), xhape_core::FrameRate::Fps25, None)
        .unwrap();
    let state = app
        .timeline_edit(
            state.project,
            Request::AddTrack {
                kind: NewTrack::Voice,
                name: "Voice".into(),
            },
        )
        .unwrap();
    let track = state.project.timelines[0].tracks[0].id.clone();
    let state = app
        .timeline_edit(state.project, Request::AddOrder { track, at: 100 })
        .unwrap();
    let window = EditorWindow::new().unwrap();
    window.show().unwrap();
    let mut view = TimelineView::default();
    view.attach(&window);
    view.load(&window, &state.project, &state.active, &str::to_owned);
    view.resize(&window, 1500.0, 600.0);
    view.set_zoom(&window, 1.6, 0.0);
    let y = view.lanes().lanes[0].y + 20.0;
    view.press(&window, 170.0, y, Mods::default());
    assert!(view.release(&window).is_none());
    view.press(&window, 170.0, y, Mods::default());
    // Three frames from the origin, the magnet brings the preview to zero.
    view.pointer(&window, 15.0, y, false);
    let data = window.global::<TimelineData>();
    assert_eq!(data.get_ghosts().row_data(0).unwrap().x, 0.0);
    view.pointer(&window, 0.0, y, true);
    assert_eq!(data.get_ghosts().row_count(), 1);
    let request = view.release(&window).unwrap();
    assert_eq!(data.get_ghosts().row_count(), 0);
    assert!(matches!(
        request,
        Request::Operator(OperatorOp::MoveOrder { at: 0, .. })
    ));
    let mut doc = xhape_app::history::Document::new(state.project);
    let moved = app.timeline_edit(doc.project().clone(), request).unwrap();
    doc.apply(moved.project, moved.active);
    let anchor = |project: &xhape_project::Project| match &project.timelines[0].tracks[0].kind {
        TrackKind::Operator { orders, .. } => orders[0].at,
        _ => panic!("expected a voice track"),
    };
    assert_eq!(anchor(doc.project()), 0);
    doc.undo();
    assert_eq!(anchor(doc.project()), 100);
    doc.redo();
    assert_eq!(anchor(doc.project()), 0);
}
