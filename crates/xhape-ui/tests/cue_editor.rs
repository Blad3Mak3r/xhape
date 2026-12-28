//! The real cue editor on the testing backend (no display, no GPU, no sound card), opened through the launcher as
//! `vj_editor.rs` opens the VJ one, and driven with the pointer.
//!
//! The backend has one event loop per process, so this file holds a single `#[test]`, which runs every step in order.

use std::path::Path;
use std::rc::Rc;
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use slint::platform::{Key, PointerEventButton, WindowEvent};
use slint::{ComponentHandle, LogicalPosition, LogicalSize, Model};
use xhape_app::timeline_view::edit::Request;
use xhape_app::{App, Paths};
use xhape_core::FrameRate;
use xhape_project::{ItemOp, TrackKind};
use xhape_ui::cue_editor::CueEditor;
use xhape_ui::shell::{Shell, on_editor};
use xhape_ui::{InspectorRow, TimelineData};

/// How long a step may take before the test gives up on it: a loaded runner is slow, and a step that works ends at once.
const PATIENCE: Duration = Duration::from_secs(30);

/// Where the notes of the show are, in frames.
const NOTES: [f64; 3] = [0.0, 100.0, 250.0];
/// The top left corner of the lanes in the window, and their scale as a show opens.
const LANES: (f32, f32) = (248.0, 296.0);
const PIXELS_PER_FRAME: f32 = 1.6;

/// Runs `job` with the open editor on the UI thread and answers what it says; `None` while no editor is open.
fn try_ui<T: Send + 'static>(job: impl FnOnce(&Rc<CueEditor>) -> T + Send + 'static) -> Option<T> {
    let (answer, answered) = mpsc::channel();
    on_editor(move |editor| {
        let _ = answer.send(job(editor));
    });
    answered.recv_timeout(PATIENCE).ok()
}

fn ui<T: Send + 'static>(job: impl FnOnce(&Rc<CueEditor>) -> T + Send + 'static) -> T {
    try_ui(job).expect("the cue editor is open and answers")
}

/// Waits until `ready` holds for the open editor.
#[track_caller]
fn until(what: &str, ready: impl Fn(&Rc<CueEditor>) -> bool + Clone + Send + 'static) {
    let begun = Instant::now();
    while !try_ui(ready.clone()).unwrap_or(false) {
        assert!(begun.elapsed() < PATIENCE, "never happened: {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn data(editor: &CueEditor) -> TimelineData<'_> {
    editor.window().global::<TimelineData>()
}

/// Clicks a point of the window and answers the title of the Selection panel.
fn click(x: f32, y: f32) -> String {
    ui(move |editor| {
        let window = editor.window().window();
        let position = LogicalPosition::new(x, y);
        let button = PointerEventButton::Left;
        window.dispatch_event(WindowEvent::PointerMoved { position });
        window.dispatch_event(WindowEvent::PointerPressed { position, button });
        window.dispatch_event(WindowEvent::PointerReleased { position, button });
        data(editor).get_selection_title().to_string()
    })
}

/// Turns the wheel `y` pixels at a point of the window, with `held` down, and answers the zoom shown.
fn wheel(x: f32, y: f32, turn: f32, held: Option<Key>) -> String {
    ui(move |editor| {
        let window = editor.window().window();
        if let Some(key) = held {
            window.dispatch_event(WindowEvent::KeyPressed { text: key.into() });
        }
        window.dispatch_event(WindowEvent::PointerScrolled {
            position: LogicalPosition::new(x, y),
            delta_x: 0.0,
            delta_y: turn,
        });
        if let Some(key) = held {
            window.dispatch_event(WindowEvent::KeyReleased { text: key.into() });
        }
        data(editor).get_zoom_text().to_string()
    })
}

#[test]
fn the_timeline_zooms_with_the_wheel_and_keeps_its_ruler() {
    i_slint_backend_testing::init_integration_test_with_system_time();
    let folder = tempfile::tempdir().unwrap();
    let app = Arc::new(App::new(Paths {
        data: folder.path().join("data"),
        logs: folder.path().join("logs"),
        cache: folder.path().join("cache"),
    }));
    let path = folder.path().join("show.xhape");
    let state = app
        .project_new("Friday".into(), FrameRate::Fps25, None)
        .unwrap();
    let mut project = app.timeline_set_ruler(state.project, true).unwrap().project;
    for at in NOTES {
        let note = ItemOp::AddNote {
            track_id: None,
            at,
            track_name: "Notes".into(),
        };
        project = app.item_edit(project, note).unwrap().state.project;
    }
    app.project_save(project, path.clone()).unwrap();
    app.project_close().unwrap();
    app.pending_open().set(path.clone());
    let shell = Shell::install(Arc::clone(&app));
    shell.start().unwrap();

    let steps = std::thread::spawn(move || {
        let ran = std::panic::catch_unwind(|| {
            opens_with_its_ruler();
            a_click_outside_clears_the_selection();
            zooms();
            the_keys_of_the_marks_and_timelines(&app);
            a_text_is_written_and_given_an_effect();
            saves_the_ruler(&path);
        });
        let _ = slint::quit_event_loop();
        ran
    });
    slint::run_event_loop_until_quit().unwrap();
    if let Err(failure) = steps.join().unwrap() {
        std::panic::resume_unwind(failure);
    }
}

fn opens_with_its_ruler() {
    until("the show opens", |e| e.window().get_show_name() == "Friday");
    ui(|editor| {
        let window = editor.window().window();
        window.dispatch_event(WindowEvent::Resized {
            size: LogicalSize::new(1600.0, 900.0),
        });
        window.dispatch_event(WindowEvent::WindowActiveChanged(true));
        assert_eq!(data(editor).get_ruler_mode(), 1, "it was saved in bars");
        assert!(!editor.window().get_dirty(), "a show just opened is saved");
    });
}

/// Presses Ctrl+A and answers the title of the Selection panel.
fn select_all(editor: &CueEditor) -> String {
    let window = editor.window().window();
    let control = slint::SharedString::from(Key::Control);
    for text in [control.clone(), "a".into()] {
        window.dispatch_event(WindowEvent::KeyPressed { text });
    }
    for text in ["a".into(), control] {
        window.dispatch_event(WindowEvent::KeyReleased { text });
    }
    data(editor).get_selection_title().to_string()
}

fn a_click_outside_clears_the_selection() {
    const NOTHING: &str = "";
    // The shortcuts are read from the preferences on a thread.
    until("the keys select", |e| select_all(e) == "3 items selected");
    let all = || ui(|editor| select_all(editor));
    let (lanes, headers) = (LANES, 100.0);
    let note = |at: f64| lanes.0 + at as f32 * PIXELS_PER_FRAME + 4.0;
    // On the lane after them, under the lanes and under the track names.
    for (x, y) in [
        (note(NOTES[2]) + 300.0, lanes.1 + 20.0),
        (note(NOTES[1]), 800.0),
        (headers, 800.0),
    ] {
        assert_eq!(all(), "3 items selected");
        assert_eq!(click(x, y), NOTHING, "at {x}, {y}");
    }
    // On one of them: a note with no text yet takes the keys, to be typed.
    assert_eq!(all(), "3 items selected");
    assert_eq!(click(note(NOTES[1]), lanes.1 + 20.0), "Empty note");
    ui(|editor| {
        let window = editor.window().window();
        for text in ["h", "i"] {
            window.dispatch_event(WindowEvent::KeyPressed { text: text.into() });
            window.dispatch_event(WindowEvent::KeyReleased { text: text.into() });
        }
    });
    // What was typed stays, and the keys are those of the timeline again.
    assert_eq!(click(headers, 800.0), NOTHING);
    assert_eq!(all(), "3 items selected");
    assert_ne!(click(note(NOTES[1]), lanes.1 + 20.0), "Empty note");
    assert_eq!(click(headers, 800.0), NOTHING);
}

fn zooms() {
    let (ruler, markers, lanes, headers) = (
        (700.0, 229.0),
        (700.0, 257.0),
        (700.0, 500.0),
        (100.0, 500.0),
    );
    assert_eq!(wheel(ruler.0, ruler.1, 60.0, None), "125%");
    assert_eq!(wheel(markers.0, markers.1, -60.0, None), "100%");
    let control = Some(Key::Control);
    for at in [ruler, markers, lanes, headers] {
        assert_eq!(wheel(at.0, at.1, 60.0, control), "125%", "{at:?}");
        assert_eq!(wheel(at.0, at.1, -60.0, control), "100%", "{at:?}");
    }
    for at in [lanes, headers] {
        assert_eq!(wheel(at.0, at.1, 60.0, None), "100%", "it scrolls: {at:?}");
    }
    assert_eq!(wheel(ruler.0, ruler.1, 60.0, Some(Key::Shift)), "100%");
    // The small steps of a trackpad add up to one of a wheel.
    for _ in 0..9 {
        wheel(ruler.0, ruler.1, 6.0, None);
    }
    assert_eq!(wheel(ruler.0, ruler.1, 6.0, None), "125%");
}

/// Presses a key with `held` down.
fn press(editor: &CueEditor, held: Option<Key>, key: impl Into<slint::SharedString>) {
    let window = editor.window().window();
    let (held, key) = (held.map(slint::SharedString::from), key.into());
    for text in held.iter().chain([&key]).cloned() {
        window.dispatch_event(WindowEvent::KeyPressed { text });
    }
    for text in [key].into_iter().chain(held) {
        window.dispatch_event(WindowEvent::KeyReleased { text });
    }
}

fn the_keys_of_the_marks_and_timelines(app: &Arc<App>) {
    let shown = Arc::clone(app);
    let timelines = move || shown.project_document().unwrap().unwrap().project.timelines;
    ui(|editor| {
        press(editor, None, "m");
        assert_eq!(select_all(editor), "3 items selected");
        press(editor, None, "r");
        press(editor, None, Key::Escape);
    });
    let first = timelines().remove(0);
    assert_eq!(first.markers.len(), 1);
    let spans: Vec<_> = first.regions.iter().map(|r| r.start).collect();
    assert_eq!(spans, [NOTES[0] as u64], "it covers the notes");

    ui(|editor| {
        let panel = data(editor).get_inspector_open();
        press(editor, Some(Key::Control), "b");
        assert_ne!(data(editor).get_inspector_open(), panel);
        press(editor, Some(Key::Control), "b");
        assert_eq!(data(editor).get_inspector_open(), panel);

        data(editor).invoke_timeline_added();
        assert_eq!(data(editor).get_current(), 1);
        press(editor, Some(Key::Control), Key::PageUp);
        assert_eq!(data(editor).get_current(), 0);
        press(editor, Some(Key::Control), Key::PageDown);
        assert_eq!(data(editor).get_current(), 1);
        // There is none after it.
        press(editor, Some(Key::Control), Key::PageDown);
        assert_eq!(data(editor).get_current(), 1);
        press(editor, None, "n");
    });
    assert_eq!(timelines()[1].tracks.len(), 1, "a track for the note");
    // The note, the timeline, the region and the marker.
    ui(|editor| (0..4).for_each(|_| undo(editor)));
    until("they are undone", move |_| {
        let left = timelines();
        left.len() == 1 && left[0].markers.is_empty() && left[0].regions.is_empty()
    });
}

/// The row `key` of the Selection panel.
fn row(editor: &CueEditor, key: &str) -> InspectorRow {
    let rows = data(editor).get_inspector();
    let found = rows.iter().find(|row| row.key.ends_with(key));
    found.unwrap_or_else(|| panic!("the panel has no {key}"))
}

fn undo(editor: &CueEditor) {
    let window = editor.window().window();
    let control = slint::SharedString::from(Key::Control);
    for text in [control.clone(), "z".into()] {
        window.dispatch_event(WindowEvent::KeyPressed { text });
    }
    for text in ["z".into(), control] {
        window.dispatch_event(WindowEvent::KeyReleased { text });
    }
}

fn a_text_is_written_and_given_an_effect() {
    ui(|editor| {
        editor.edit(Request::AddText {
            track: None,
            at: 500,
            text: "Welcome".into(),
            track_name: "Text".into(),
        });
        // It is the one selected, ready to be written.
        assert_eq!(row(editor, "text/text").value, "Welcome");
        data(editor).invoke_inspector_committed("text/text".into(), "Hello".into());
        assert_eq!(row(editor, "text/text").value, "Hello");

        // A drag is followed as it moves and undone at once.
        assert_eq!(row(editor, "text/size").value, "12 %");
        for (at, done) in [(0.2, false), (0.4, false), (0.5, true)] {
            data(editor).invoke_inspector_slid("text/size".into(), at, done);
        }
        assert_eq!(row(editor, "text/size").value, "51 %");
        undo(editor);
        assert_eq!(row(editor, "text/size").value, "12 %");

        data(editor).invoke_inspector_coloured("text/colour".into(), "#ff0000".into());
        data(editor).invoke_inspector_coloured("text/colour".into(), "#00ff00".into());
        data(editor).invoke_inspector_let_go();
        assert_eq!(row(editor, "text/colour").value, "#00ff00");

        // The first row of the list is a heading, which adds nothing.
        let before = data(editor).get_inspector().row_count();
        data(editor).invoke_inspector_picked("fx.add".into(), 0);
        assert_eq!(data(editor).get_inspector().row_count(), before);
        data(editor).invoke_inspector_picked("fx.add".into(), 1);
        assert!(data(editor).get_inspector().row_count() > before);
        for row in data(editor).get_inspector().iter() {
            let said = [&row.label, &row.value].map(|text| text.to_string());
            let keyed = |text: &String| text.starts_with("vj.") || text.starts_with("textClip.");
            assert!(!said.iter().any(keyed), "{} has no words", row.key);
        }
    });
}

fn saves_the_ruler(path: &Path) {
    ui(|editor| {
        data(editor).invoke_ruler_picked(0);
        assert_eq!(data(editor).get_ruler_mode(), 0);
        assert!(editor.window().get_dirty(), "the ruler is unsaved work");
        let window = editor.window().window();
        let text = slint::SharedString::from(Key::Control);
        window.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        window.dispatch_event(WindowEvent::KeyPressed { text: "s".into() });
        window.dispatch_event(WindowEvent::KeyReleased { text: "s".into() });
        window.dispatch_event(WindowEvent::KeyReleased { text });
    });
    until("the show is saved", |e| !e.window().get_dirty());
    let project = xhape_project::open(path).unwrap().0;
    assert!(!project.ruler_bars);
    let clips = project.timelines[0].tracks.iter();
    let mut clips = clips.filter_map(|track| match &track.kind {
        TrackKind::Video { clips } => clips.first(),
        _ => None,
    });
    let text = clips.next().expect("the text is saved");
    assert_eq!(text.text.as_ref().unwrap().text, "Hello");
    assert_eq!(text.effects.len(), 1);
}
