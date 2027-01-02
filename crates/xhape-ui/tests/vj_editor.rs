//! The real VJ editor on the testing backend (no display, no GPU, no sound card): a show opened as the app opens it,
//! through the launcher, and driven with the pointer and the keyboard. It looks at what the window shows and at what
//! the file holds, so it covers the way from a click to the backend and back, which the tests of each half do not.
//!
//! The backend has one event loop per process, so this file holds a single `#[test]`, which runs every step in order.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use i_slint_backend_testing::ElementHandle;
use slint::platform::{Key, PointerEventButton, WindowEvent};
use slint::{ComponentHandle, LogicalPosition, LogicalSize, Model, SharedString};
use xhape_app::vj::control::{Change, Controlled};
use xhape_app::{App, Event, Paths};
use xhape_core::FrameRate;
use xhape_project::generator::Generator;
use xhape_project::vj::DropAt;
use xhape_project::{ProjectMode, VjOp};
use xhape_ui::shell::{Shell, on_vj};
use xhape_ui::vj_editor::VjEditor;
use xhape_ui::{DockData, InspectorData, LibraryData, MapState, VjCell, VjData, VjLayer};

/// How long a step may take before the test gives up on it: a loaded runner is slow, and a step that works ends at once.
const PATIENCE: Duration = Duration::from_secs(30);

/// Runs `job` with the open editor on the UI thread and answers what it says; `None` while no editor is open.
fn try_ui<T: Send + 'static>(job: impl FnOnce(&Rc<VjEditor>) -> T + Send + 'static) -> Option<T> {
    let (answer, answered) = mpsc::channel();
    on_vj(move |editor| {
        let _ = answer.send(job(editor));
    });
    answered.recv_timeout(PATIENCE).ok()
}

fn ui<T: Send + 'static>(job: impl FnOnce(&Rc<VjEditor>) -> T + Send + 'static) -> T {
    try_ui(job).expect("the VJ editor is open and answers")
}

/// Waits until `ready` holds for the open editor.
#[track_caller]
fn until(what: &str, ready: impl Fn(&Rc<VjEditor>) -> bool + Clone + Send + 'static) {
    let begun = Instant::now();
    while !try_ui(ready.clone()).unwrap_or(false) {
        assert!(begun.elapsed() < PATIENCE, "never happened: {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn data(editor: &VjEditor) -> VjData<'_> {
    editor.window().global::<VjData>()
}

fn rows(editor: &VjEditor) -> Vec<VjLayer> {
    data(editor)
        .get_rows()
        .iter()
        .map(|row| row.layer.row_data(0).unwrap())
        .collect()
}

fn cells(editor: &VjEditor) -> Vec<VjCell> {
    data(editor)
        .get_rows()
        .iter()
        .flat_map(|row| row.cells.iter().collect::<Vec<_>>())
        .collect()
}

/// The first cell whose clip is called `name`.
fn cell(editor: &VjEditor, name: &str) -> Option<VjCell> {
    cells(editor).into_iter().find(|cell| cell.name == name)
}

/// Selects the clip called `name`, without launching it.
fn select(editor: &VjEditor, name: &str) {
    let mut cells = cells(editor).into_iter();
    let at = cells.position(|cell| cell.name == name).unwrap();
    let columns = data(editor).get_columns().row_count();
    data(editor).invoke_cell_selected((at / columns) as i32, (at % columns) as i32);
}

/// Clicks with the left button in the middle of the element called `label`, the `nth` of them.
#[track_caller]
fn click(label: &'static str, nth: usize) {
    let clicked = ui(move |editor| {
        let window = editor.window();
        let Some(element) = ElementHandle::find_by_accessible_label(window, label).nth(nth) else {
            return false;
        };
        let (at, size) = (element.absolute_position(), element.size());
        let position = LogicalPosition::new(at.x + size.width / 2.0, at.y + size.height / 2.0);
        let button = PointerEventButton::Left;
        for event in [
            WindowEvent::PointerMoved { position },
            WindowEvent::PointerPressed { position, button },
            WindowEvent::PointerReleased { position, button },
        ] {
            window.window().dispatch_event(event);
        }
        true
    });
    assert!(clicked, "no {label:?} to click");
}

/// Chooses the option called `name` in the inspector.
#[track_caller]
fn pick(editor: &VjEditor, name: &str) {
    let window = editor.window();
    for leaf in window.global::<DockData>().get_leaves().iter() {
        for (at, row) in leaf.rows.iter().enumerate() {
            if let Some(option) = row.segments.iter().position(|option| option.text == name) {
                let inspector = window.global::<InspectorData>();
                return inspector.invoke_picked(at as i32, option as i32);
            }
        }
    }
    panic!("the inspector has no {name:?}");
}

/// Presses `key` with `held` down, as the keyboard sends them.
fn press(held: &[Key], key: impl Into<SharedString>) {
    let held: Vec<SharedString> = held.iter().map(|key| (*key).into()).collect();
    let key = key.into();
    ui(move |editor| {
        let window = editor.window().window();
        for text in held.iter().chain([&key]) {
            window.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        }
        for text in [&key].into_iter().chain(held.iter().rev()) {
            window.dispatch_event(WindowEvent::KeyReleased { text: text.clone() });
        }
    });
}

/// Drops a generator from the library on the cell at `row` and `column`, and names the clip.
#[track_caller]
fn drop_generator(row: i32, column: i32, name: &'static str) {
    let generator = serde_json::to_string(&Generator::Solid {
        colour: "#ff0000".into(),
    })
    .unwrap();
    ui(move |editor| {
        let data = data(editor);
        data.invoke_cell_dropped(row, column, 0, format!("generator:{generator}").into());
        data.invoke_cell_renamed(row, column, name.into());
    });
    until("the dropped clip is in the grid", move |e| {
        cell(e, name).is_some()
    });
}

/// The videos being read, and the most there were at once: each from its first step to the last, its sound.
#[derive(Default)]
struct Reading {
    now: HashSet<String>,
    done: usize,
    most: usize,
}

fn watch_reading(app: &App) -> Arc<Mutex<Reading>> {
    let reading = Arc::new(Mutex::new(Reading::default()));
    let seen = Arc::clone(&reading);
    app.events().subscribe(move |event| {
        let Event::MediaProgress(step) = event else {
            return;
        };
        let mut reading = seen.lock().unwrap();
        if step.stage == "sound" && step.done {
            reading.now.remove(&step.asset);
            reading.done += 1;
        } else {
            reading.now.insert(step.asset.clone());
            reading.most = reading.most.max(reading.now.len());
        }
    });
    reading
}

fn a_show_with_many_videos_reads_a_few_at_a_time(reading: &Arc<Mutex<Reading>>) {
    let seen = Arc::clone(reading);
    until("every video is read", move |e| {
        seen.lock().unwrap().done == 1 + SPARE_VIDEOS && data(e).get_total() == 0
    });
    let most = reading.lock().unwrap().most;
    assert!(most <= 3, "{most} were read at once");
}

/// The videos of the show that no clip plays.
const SPARE_VIDEOS: usize = 12;

/// A VJ show on disk, with a video called "Tone" in the first cell of the bottom layer.
fn show(app: &App, folder: &Path) -> PathBuf {
    let path = folder.join("show.xhape");
    let state = app
        .project_new("Friday".into(), FrameRate::Fps25, Some(ProjectMode::Vj))
        .unwrap();
    let layer = state.project.vj.layers[0].id.clone();
    let column = state.project.vj.decks[0].columns[0].id.clone();
    let video =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../xhape-video/tests/fixtures/tone.mp4");
    let placed = app
        .project_drop_vj(state.project, &[video], &layer, DropAt::Cell { column })
        .unwrap();
    let silent =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../xhape-video/tests/fixtures/gray25.mp4");
    let spare = (0..SPARE_VIDEOS).map(|at| {
        let copy = folder.join(format!("spare {at}.mp4"));
        std::fs::copy(&silent, &copy).unwrap();
        copy
    });
    let mut project = app
        .project_add_vj_media(placed.state.project, &spare.collect::<Vec<_>>())
        .unwrap()
        .state
        .project;
    // A save keeps the videos no clip plays only when they are favourites.
    for video in &mut project.videos {
        video.favorite = true;
    }
    let clip = project.vj.layers[0].clips[0].id.clone();
    let asset = project.videos[0].id.clone();
    let name = "Tone".into();
    app.vj_edit(Some(project), VjOp::RenameClip { clip, name })
        .unwrap();
    // A clip follows the show's tempo from the one of its video.
    let value = "120".into();
    let state = app
        .vj_edit(None, VjOp::SetVideoBpm { asset, value })
        .unwrap();
    app.project_save(state.project, path.clone()).unwrap();
    app.project_close().unwrap();
    path
}

#[test]
fn a_show_is_edited_played_and_saved_from_the_window() {
    i_slint_backend_testing::init_integration_test_with_system_time();
    let folder = tempfile::tempdir().unwrap();
    let app = Arc::new(App::new(Paths {
        data: folder.path().join("data"),
        logs: folder.path().join("logs"),
        cache: folder.path().join("cache"),
    }));
    let path = show(&app, folder.path());
    let reading = watch_reading(&app);
    app.pending_open().set(path.clone());
    // What a key does to the show reaches the window as an event.
    xhape_ui::events::bridge(&app);
    app.control_start();
    let shell = Shell::install(Arc::clone(&app));
    shell.start().unwrap();

    // The steps run on a thread of their own, as the person does, and the window on this one.
    let steps = std::thread::spawn(move || {
        let ran = std::panic::catch_unwind(|| {
            opens();
            a_show_with_many_videos_reads_a_few_at_a_time(&reading);
            the_library_fits_its_panel();
            edits_undo_and_redo();
            plays_and_stops();
            a_key_is_mapped_to_a_clip();
            a_mapped_key_plays_whatever_was_clicked();
            waits_for_the_beat();
            a_synced_clip_waits_for_the_beat_by_itself();
            faders_are_one_step_each();
            a_controllers_moves_are_drawn_together(&app);
            a_number_of_the_inspector_has_a_fader();
            the_pitch_is_kept_only_by_a_clip_with_sound();
            an_envelope_is_drawn_with_the_pointer();
            groups_eject_their_clips();
            decks_and_columns();
            copies_and_deletes_from_the_keyboard();
            acts_on_several_clips_at_once();
            plays_but_does_not_edit_while_locked();
            tools_open_over_the_show();
            saves(&path);
            asks_before_leaving_with_clips_on_air();
            asks_before_leaving_unsaved_work();
        });
        let _ = slint::quit_event_loop();
        ran
    });
    slint::run_event_loop_until_quit().unwrap();
    if let Err(failure) = steps.join().unwrap() {
        std::panic::resume_unwind(failure);
    }
}

fn opens() {
    until("the show opens", |e| {
        e.window().get_show_name() == "Friday" && !data(e).get_rows().iter().next().is_none()
    });
    ui(|editor| {
        let window = editor.window().window();
        window.dispatch_event(WindowEvent::Resized {
            size: LogicalSize::new(1600.0, 900.0),
        });
        window.dispatch_event(WindowEvent::WindowActiveChanged(true));
        assert!(!editor.window().get_dirty(), "a show just opened is saved");
    });
    // The shortcuts are read from the preferences on a thread.
    until("the panels are laid out", |e| {
        !e.open_panel_ids().is_empty()
    });
}

/// The files and generators fill the width of the panel as it opens, and again once the larger copy is closed.
fn the_library_fits_its_panel() {
    fn panel(e: &VjEditor) -> Option<(usize, xhape_ui::DockLeaf)> {
        let leaves = e.window().global::<DockData>().get_leaves();
        leaves.iter().enumerate().find(|(_, leaf)| leaf.kind == 2)
    }
    fn fits(e: &VjEditor, width: f32) -> bool {
        let list = e.window().global::<LibraryData>().get_lists().row_data(1);
        let edge = list
            .iter()
            .flat_map(|list| list.items.iter())
            .map(|item| item.x + item.w)
            .fold(0.0, f32::max);
        (width - 12.0 - edge).abs() < 1.0
    }
    fn pick(tab: i32) {
        ui(move |e| {
            let (at, _) = panel(e).unwrap();
            e.window()
                .global::<DockData>()
                .invoke_tab_picked(at as i32, tab);
        });
    }
    let expand = |tab| ui(move |e| e.window().global::<LibraryData>().set_expanded(tab));
    until("the library has a panel", |e| panel(e).is_some());
    pick(1);
    let docked = |e: &Rc<VjEditor>| panel(e).is_some_and(|(_, leaf)| fits(e, leaf.width));
    until("the generators fill the panel", docked);
    expand(1);
    until("they fill the larger copy", |e| fits(e, 840.0));
    expand(-1);
    until("they fill the panel again", docked);
    pick(0);
}

fn edits_undo_and_redo() {
    drop_generator(0, 0, "Red");
    ui(|editor| assert!(editor.window().get_dirty(), "an edit is unsaved work"));
    press(&[Key::Control], "z");
    until("the name is undone", |e| cell(e, "Red").is_none());
    press(&[Key::Control], "y");
    until("the name is redone", |e| cell(e, "Red").is_some());
}

fn plays_and_stops() {
    click("Red", 0);
    until("a click plays the clip", |e| {
        cell(e, "Red").is_some_and(|cell| cell.live && cell.selected)
    });
    click("Blackout", 0);
    until("blackout is on", |e| data(e).get_blackout());
    click("Blackout", 0);
    until("blackout is off", |e| !data(e).get_blackout());
    ui(|e| data(e).invoke_cell_launched(0, 1));
    until("an empty cell stops its layer", |e| {
        cell(e, "Red").is_some_and(|cell| !cell.live)
    });
}

/// The clip is clicked in map mode and the next key is its own, there and once the mode is off.
fn a_key_is_mapped_to_a_clip() {
    let tag = |e: &VjEditor| {
        let clip = cell(e, "Red").unwrap().clip;
        let state = e.window().global::<MapState>();
        state.invoke_mark_tag("clipLaunch".into(), clip, false)
    };
    let mapping = |e: &Rc<VjEditor>| e.window().global::<MapState>().get_on();
    press(&[Key::Control, Key::Shift], "k");
    until("map mode is on", mapping);
    ui(|e| {
        let clip = cell(e, "Red").unwrap().clip;
        let state = e.window().global::<MapState>();
        state.invoke_pick("clipLaunch".into(), clip);
    });
    press(&[], "q");
    until("the clip shows its key", move |e| tag(e) == "Q");
    press(&[], Key::Escape);
    until("map mode is off", move |e| !mapping(e));
    press(&[], "q");
    until("the key plays the clip", |e| {
        cell(e, "Red").is_some_and(|cell| cell.live)
    });
    ui(|e| data(e).invoke_cell_launched(0, 1));
    until("an empty cell stops its layer", |e| {
        cell(e, "Red").is_some_and(|cell| !cell.live)
    });
}

/// The Q of the step before plays its clip after a click that takes the focus to a control that is then gone, and after
/// a typed number, which leaves the focus nowhere.
fn a_mapped_key_plays_whatever_was_clicked() {
    let plays = |after: &str| {
        press(&[], "q");
        until(&format!("the key plays the clip after {after}"), |e| {
            cell(e, "Red").is_some_and(|cell| cell.live)
        });
        ui(|e| data(e).invoke_cell_launched(0, 1));
        until("an empty cell stops its layer", |e| {
            cell(e, "Red").is_some_and(|cell| !cell.live)
        });
    };
    resize(2400.0);
    ui(|e| select(e, "Red"));
    let heads =
        |e: &VjEditor| ElementHandle::find_by_accessible_label(e.window(), "Transport").count();
    until("the inspector shows the clip", move |e| heads(e) > 0);
    for fold in ["a fold", "an unfold"] {
        click("Transport", 0);
        plays(fold);
    }
    resize(900.0);
    click("Tempo", 0);
    for key in ["1", "3", "0"] {
        press(&[], key);
    }
    press(&[], Key::Return);
    until("the tempo is the typed one", |e| {
        data(e).get_bpm() == "130.00"
    });
    // The window does this before each key it hears, which this test sends past it.
    ui(|e| e.keep_keys());
    plays("a typed tempo");
}

/// Stops the beat, so that what waits for it is still waiting when the test looks, or lets it go on.
fn hold_the_beat(on: bool) {
    ui(|e| data(e).invoke_hold_toggled());
    until("the beat obeys", move |e| data(e).get_held() == on);
}

fn waits_for_the_beat() {
    ui(|e| data(e).invoke_quantum_picked(2));
    hold_the_beat(true);
    click("Red", 0);
    // What the watcher read just before the click may be drawn for a moment after it.
    until("it waits for the bar", |e| {
        cell(e, "Red")
            .is_some_and(|red| red.pending && !red.live && (1..=4).contains(&red.wait_beats))
    });
    hold_the_beat(false);
    until("it plays at the bar", |e| {
        cell(e, "Red").is_some_and(|cell| cell.live && !cell.pending)
    });
    ui(|e| data(e).invoke_quantum_picked(0));
}

fn a_synced_clip_waits_for_the_beat_by_itself() {
    until("the video is read", |e| {
        cell(e, "Tone").is_some_and(|cell| cell.state == 0)
    });
    ui(|e| {
        select(e, "Tone");
        pick(e, "Sync");
    });
    hold_the_beat(true);
    click("Tone", 0);
    until("it waits for the beat", |e| {
        cell(e, "Tone").is_some_and(|cell| cell.pending && !cell.live)
    });
    hold_the_beat(false);
    until("it plays at the beat", |e| {
        cell(e, "Tone").is_some_and(|cell| cell.live && !cell.pending)
    });
}

fn faders_are_one_step_each() {
    let master = |e: &VjEditor| rows(e)[0].master;
    ui(|e| {
        let data = data(e);
        for value in [0.9, 0.6, 0.3] {
            data.invoke_fader_moved(0, 0, value);
        }
        data.invoke_fader_set(0, 0, 0.3);
    });
    until("the fader stays where it was let go", move |e| {
        master(e) == 0.3
    });
    press(&[Key::Control], "z");
    until("one undo takes the whole drag back", move |e| {
        master(e) == 1.0
    });
}

/// The moves of a controller can come faster than the window draws: they are taken at once and drawn together.
fn a_controllers_moves_are_drawn_together(app: &App) {
    let master = |e: &VjEditor| rows(e)[0].master;
    let document = app
        .session()
        .lock()
        .unwrap()
        .recovery_revision()
        .0
        .to_owned();
    ui(move |e| {
        let layer = rows(e)[0].id.to_string();
        let tell = |change| {
            e.controlled(Controlled {
                document: document.clone(),
                change,
            });
        };
        for value in [0.8, 0.6, 0.4] {
            let layer = layer.clone();
            tell(Change::Moves {
                ops: vec![VjOp::LayerMaster { layer, value }],
                upto: 0,
            });
            assert_eq!(master(e), 1.0, "nothing is drawn for a move alone");
        }
        tell(Change::Rest);
    });
    until("the last move is drawn", move |e| master(e) == 0.4);
    press(&[Key::Control], "z");
    until("one undo takes the whole sweep back", move |e| {
        master(e) == 1.0
    });
}

/// The points of the first curve the inspector shows.
fn curve(editor: &VjEditor) -> Vec<(f32, f32)> {
    let leaves = editor.window().global::<DockData>().get_leaves();
    leaves
        .iter()
        .flat_map(|leaf| leaf.rows.iter().collect::<Vec<_>>())
        .find(|row| row.points.row_count() > 0)
        .map(|row| row.points.iter().map(|at| (at.x, at.y)).collect())
        .unwrap_or_default()
}

/// Drags with the left button from the middle of the point `nth` of the curve, a move at a time, or double-clicks
/// `by` away from it when `twice`.
fn on_point(nth: usize, by: (f32, f32), twice: bool) {
    ui(move |editor| {
        let window = editor.window();
        let label = format!("Point {nth}");
        let point = ElementHandle::find_by_accessible_label(window, &label)
            .next()
            .expect("the point is drawn");
        let (at, size) = (point.absolute_position(), point.size());
        let middle = (at.x + size.width / 2.0, at.y + size.height / 2.0);
        let button = PointerEventButton::Left;
        let send = |event| window.window().dispatch_event(event);
        let along =
            |part: f32| LogicalPosition::new(middle.0 + by.0 * part, middle.1 + by.1 * part);
        if twice {
            let position = along(1.0);
            send(WindowEvent::PointerMoved { position });
            for _ in 0..2 {
                send(WindowEvent::PointerPressed { position, button });
                send(WindowEvent::PointerReleased { position, button });
            }
            return;
        }
        let position = along(0.0);
        send(WindowEvent::PointerMoved { position });
        send(WindowEvent::PointerPressed { position, button });
        for part in [0.25, 0.5, 0.75, 1.0] {
            let position = along(part);
            send(WindowEvent::PointerMoved { position });
        }
        let position = along(1.0);
        send(WindowEvent::PointerReleased { position, button });
    });
}

/// Makes the window `height` tall.
fn resize(height: f32) {
    ui(move |e| {
        let size = LogicalSize::new(1600.0, height);
        e.window()
            .window()
            .dispatch_event(WindowEvent::Resized { size });
    });
}

/// The first number the inspector shows with a fader: its label and where along its range it is.
fn fader(editor: &VjEditor) -> Option<(SharedString, f32)> {
    let leaves = editor.window().global::<DockData>().get_leaves();
    leaves
        .iter()
        .flat_map(|leaf| leaf.rows.iter().collect::<Vec<_>>())
        .find(|row| row.kind == 2 && row.a.present && !row.b.present)
        .map(|row| (row.label, row.a.fraction))
}

fn a_number_of_the_inspector_has_a_fader() {
    resize(2400.0);
    ui(|e| data(e).invoke_cell_selected(0, 0));
    until("a fader is shown", |e| fader(e).is_some());
    let at = |e: &VjEditor| fader(e).map_or(-1.0, |(_, at)| at);
    let start = ui(move |e| at(e));
    // Drags the fader from its left end to `to`, or right-clicks it.
    let hand = |to: Option<f32>| {
        ui(move |e| {
            let label = format!("{} · Right-click: reset", fader(e).unwrap().0);
            let element = ElementHandle::find_by_accessible_label(e.window(), &label)
                .next()
                .expect("the fader is drawn");
            let (from, size) = (element.absolute_position(), element.size());
            let along = |part: f32| {
                // The middle of the handle, which is 14 px wide, goes under the pointer.
                let x = from.x + 7.0 + (size.width - 14.0) * part;
                LogicalPosition::new(x, from.y + size.height / 2.0)
            };
            let send = |event| e.window().window().dispatch_event(event);
            let button = if to.is_some() {
                PointerEventButton::Left
            } else {
                PointerEventButton::Right
            };
            let position = along(0.0);
            send(WindowEvent::PointerMoved { position });
            send(WindowEvent::PointerPressed { position, button });
            let position = along(to.unwrap_or(0.0));
            send(WindowEvent::PointerMoved { position });
            send(WindowEvent::PointerReleased { position, button });
        });
    };
    let near = |a: f32, b: f32| (a - b).abs() < 0.02;

    hand(Some(0.25));
    until("the fader goes where it is dragged", move |e| {
        near(at(e), 0.25)
    });
    press(&[Key::Control], "z");
    until("one undo takes the whole drag back", move |e| {
        near(at(e), start)
    });
    hand(Some(0.75));
    until("it is dragged again", move |e| near(at(e), 0.75));
    hand(None);
    until("a right click brings back the default", move |e| {
        near(at(e), start)
    });
    resize(900.0);
}

/// Whether the Keep pitch switch of the inspector is on; `None` when it is not there.
fn keeps_pitch(editor: &VjEditor) -> Option<bool> {
    let leaves = editor.window().global::<DockData>().get_leaves();
    leaves
        .iter()
        .flat_map(|leaf| leaf.rows.iter().collect::<Vec<_>>())
        .find(|row| row.label == "Keep pitch")
        .map(|row| row.on)
}

fn the_pitch_is_kept_only_by_a_clip_with_sound() {
    resize(2400.0);
    ui(|e| select(e, "Red"));
    until("a generator has no pitch to keep", |e| {
        keeps_pitch(e).is_none()
    });
    ui(|e| select(e, "Tone"));
    until("a video with sound has", |e| keeps_pitch(e) == Some(false));
    // The first is the name of the row, and then its switch.
    click("Keep pitch", 1);
    until("it is turned on", |e| keeps_pitch(e) == Some(true));
    press(&[Key::Control], "z");
    until("and undone", |e| keeps_pitch(e) == Some(false));
    resize(900.0);
}

fn an_envelope_is_drawn_with_the_pointer() {
    // Tall enough for the whole panel, so that nothing has to be scrolled to.
    resize(2400.0);
    ui(|e| {
        data(e).invoke_cell_selected(0, 0);
        let leaves = e.window().global::<DockData>().get_leaves();
        let row = leaves.iter().find_map(|leaf| {
            let at = leaf.rows.iter().position(|row| row.a.can_modulate)?;
            Some(leaf.first + at as i32)
        });
        let inspector = e.window().global::<InspectorData>();
        inspector.invoke_modulate(row.expect("something to modulate"), 0);
        pick(e, "Envelope");
    });
    let start = vec![(0.0, 0.0), (0.1, 1.0), (1.0, 0.0)];
    let first = start.clone();
    until("the curve is drawn", move |e| curve(e) == first);

    on_point(2, (200.0, 30.0), false);
    let dragged = ui(|e| curve(e));
    assert!(dragged[1].0 > 0.15 && dragged[1].1 < 0.9, "{dragged:?}");
    assert_eq!((dragged[0], dragged[2]), (start[0], start[2]));
    // It stops at its neighbour.
    on_point(2, (-500.0, 0.0), false);
    assert_eq!(ui(|e| curve(e))[1].0, 0.0);
    press(&[Key::Control], "z");
    until("one undo takes a whole drag back", move |e| {
        curve(e) == dragged
    });
    press(&[Key::Control], "z");
    until("and another the first", move |e| curve(e) == start);

    on_point(2, (60.0, 40.0), true);
    until("a double click adds a point", |e| curve(e).len() == 4);
    on_point(3, (0.0, 0.0), true);
    until("and on a point removes it", |e| curve(e).len() == 3);
    resize(900.0);
}

fn groups_eject_their_clips() {
    ui(|e| data(e).invoke_layer_selected(0));
    let layers = ui(|e| rows(e).len());
    press(&[Key::Control], "g");
    until("the layer is in a group", |e| rows(e)[0].group_row);
    ui(move |e| {
        assert_eq!(
            rows(e).len(),
            layers + 1,
            "the header of the group is a row"
        )
    });

    click("Eject the clips of the group", 0);
    until("the clips of the group stop", |e| {
        cell(e, "Red").is_some_and(|cell| !cell.live)
    });
    ui(move |e| {
        assert!(rows(e)[0].group_row, "the group stays");
        assert_eq!(rows(e).len(), layers + 1, "with its layers");
    });

    click("Collapse group", 0);
    until("the group folds", |e| rows(e)[0].collapsed);
    click("Expand group", 0);
    until("the group unfolds", |e| !rows(e)[0].collapsed);
}

fn decks_and_columns() {
    let columns = ui(|e| data(e).get_columns().row_count());
    press(&[Key::Control], "t");
    until("a column is added", move |e| {
        data(e).get_columns().row_count() == columns + 1
    });

    click("Launch the column", 0);
    until("the column plays", |e| {
        cell(e, "Red").is_some_and(|cell| cell.live)
    });
    click("Add deck", 0);
    until("the new deck is shown, empty", |e| {
        data(e).get_decks().row_count() == 2 && cell(e, "Red").is_none()
    });
    click("Previous deck", 0);
    until("what plays keeps playing on its deck", |e| {
        cell(e, "Red").is_some_and(|cell| cell.live)
    });
}

fn copies_and_deletes_from_the_keyboard() {
    // The clip is on the row under the header of its group.
    ui(|e| data(e).invoke_cell_selected(1, 0));
    press(&[Key::Control], "c");
    ui(|e| data(e).invoke_grid_step(1, 0));
    press(&[Key::Control], "v");
    let named = |e: &VjEditor| cells(e).iter().filter(|cell| cell.name == "Red").count();
    until("the clip is pasted beside it", move |e| named(e) == 2);
    ui(|e| data(e).invoke_cell_selected(1, 1));
    press(&[], Key::Delete);
    until("the copy is deleted", move |e| named(e) == 1);
}

fn acts_on_several_clips_at_once() {
    let named = |e: &VjEditor| cells(e).iter().filter(|cell| cell.name == "Red").count();
    ui(|e| data(e).invoke_cell_selected(1, 0));
    press(&[Key::Control], "c");
    ui(|e| data(e).invoke_cell_selected(1, 1));
    press(&[Key::Control], "v");
    until("there are two clips", move |e| named(e) == 2);
    ui(|e| data(e).invoke_cell_selected(1, 0));
    ui(|e| data(e).invoke_cell_ranged(1, 1));
    let chosen = |e: &VjEditor| cells(e).iter().filter(|cell| cell.selected).count();
    ui(move |e| assert_eq!(chosen(e), 2, "Shift selects up to the clip"));
    // The menu of one of them keeps both, and its Piano goes to both.
    ui(|e| data(e).invoke_cell_menu(1, 1));
    ui(move |e| assert_eq!(chosen(e), 2, "a right click keeps the selection"));
    press(&[], Key::Delete);
    until("both are deleted", move |e| named(e) == 0);
    press(&[Key::Control], "z");
    until("one step brings both back", move |e| named(e) == 2);
    ui(|e| data(e).invoke_cell_selected(1, 1));
    press(&[], Key::Delete);
    until("the copy is deleted", move |e| named(e) == 1);
}

fn plays_but_does_not_edit_while_locked() {
    let named = |e: &VjEditor| cells(e).iter().filter(|cell| cell.name == "Red").count();
    ui(|e| data(e).invoke_lock_set(true));
    ui(|e| data(e).invoke_cell_selected(1, 0));
    press(&[], Key::Delete);
    press(&[Key::Control], "z");
    let columns = ui(|e| data(e).get_columns().row_count());
    press(&[Key::Control], "t");
    ui(move |e| {
        assert_eq!(named(e), 1, "the clip is still there");
        assert_eq!(data(e).get_columns().row_count(), columns);
        assert!(data(e).get_message().contains("locked"));
    });
    let master = ui(|e| rows(e)[1].master);
    ui(|e| data(e).invoke_fader_set(1, 0, 0.4));
    until("a fader moves", |e| (rows(e)[1].master - 0.4).abs() < 0.01);
    ui(move |e| data(e).invoke_fader_set(1, 0, master));
    ui(|e| data(e).invoke_lock_set(false));
}

fn asks_before_leaving_with_clips_on_air() {
    click("Red", 0);
    until("the clip plays", |e| {
        cell(e, "Red").is_some_and(|cell| cell.live)
    });
    ui(|e| assert!(!e.window().get_dirty()));
    ui(|e| e.window().invoke_close_editor());
    ui(|e| {
        assert!(e.window().get_asking_on_air(), "it asks first");
        e.window().set_asking_on_air(false);
    });
}

/// Neither tool may take the editor down with it: each opens over the show, which still answers and can be edited.
fn tools_open_over_the_show() {
    for tool in ["a", "k"] {
        press(&[Key::Control, Key::Shift], tool);
        let name = ui(|e| e.window().get_show_name());
        assert_eq!(name, "Friday");
    }
    press(&[Key::Control, Key::Shift], "k");
    let layers = ui(|e| rows(e).len());
    press(&[Key::Control], "l");
    until("a layer is added", move |e| rows(e).len() == layers + 1);
}

fn saves(path: &Path) {
    press(&[Key::Control], "s");
    until("the show is saved", |e| !e.window().get_dirty());
    let saved = xhape_project::open(path).unwrap().0;
    let vj = &saved.vj;
    assert_eq!((vj.groups.len(), vj.decks.len()), (1, 2));
    let clips: Vec<_> = vj.layers.iter().flat_map(|layer| &layer.clips).collect();
    assert_eq!(clips.len(), 2);
}

fn asks_before_leaving_unsaved_work() {
    press(&[Key::Control], "t");
    until("there is unsaved work", |e| e.window().get_dirty());
    ui(|e| e.window().invoke_close_editor());
    ui(|e| assert!(e.window().get_asking_unsaved(), "it asks first"));
    ui(|e| e.window().invoke_discard_and_close());
    let begun = Instant::now();
    while try_ui(|_| ()).is_some() {
        assert!(begun.elapsed() < PATIENCE, "the editor never closed");
        std::thread::sleep(Duration::from_millis(10));
    }
}
