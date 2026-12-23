//! The real cue editor on the testing backend (no display, no GPU, no sound card), opened through the launcher as
//! `vj_editor.rs` opens the VJ one, and driven with the pointer.
//!
//! The backend has one event loop per process, so this file holds a single `#[test]`, which runs every step in order.

use std::path::Path;
use std::rc::Rc;
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use slint::platform::{Key, WindowEvent};
use slint::{ComponentHandle, LogicalPosition, LogicalSize};
use xhape_app::{App, Paths};
use xhape_core::FrameRate;
use xhape_ui::TimelineData;
use xhape_ui::cue_editor::CueEditor;
use xhape_ui::shell::{Shell, on_editor};

/// How long a step may take before the test gives up on it: a loaded runner is slow, and a step that works ends at once.
const PATIENCE: Duration = Duration::from_secs(30);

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
    let state = app.timeline_set_ruler(state.project, true).unwrap();
    app.project_save(state.project, path.clone()).unwrap();
    app.project_close().unwrap();
    app.pending_open().set(path.clone());
    let shell = Shell::install(Arc::clone(&app));
    shell.start().unwrap();

    let steps = std::thread::spawn(move || {
        let ran = std::panic::catch_unwind(|| {
            opens_with_its_ruler();
            zooms();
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
    assert!(!xhape_project::open(path).unwrap().0.ruler_bars);
}
