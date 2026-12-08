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
    let rows = context::menu(&clip);
    assert!(rows.len() > 6);
    show(&rows);
    right_click(600.0, 330.0);
    shoot(&window, 1366, 768, "c2-menu-clip.png");

    let header = view.context_spot(&window, 3, (60.0, 20.0), 0);
    assert!(matches!(header, Spot::Header { .. }), "{header:?}");
    let below = view.context_spot(&window, 3, (60.0, 100_000.0), 0);
    assert_eq!(below, Spot::Tracks { playhead: 0 });
    show(&context::menu(&below));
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
