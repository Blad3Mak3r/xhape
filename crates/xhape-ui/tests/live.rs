//! The Live screen of the cue editor drawn with the software renderer and no display: a real show opened through
//! `xhape_app`, its cues and state as the backend derives them, shown by `xhape_ui::live`. The shots go to
//! `XHAPE_GALLERY_DIR` (default `target/gallery`) as `c5-*.png`. The show comes from `XHAPE_SHOW` and the test is
//! skipped without it.

mod common;

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, WindowAdapter};
use slint::{ComponentHandle, PhysicalSize, PlatformError, Rgb8Pixel};
use xhape_app::{App, Paths};
use xhape_ui::live::{LiveView, Say};
use xhape_ui::show_screen::ShowView;
use xhape_ui::timeline::TimelineView;
use xhape_ui::{EditorWindow, LiveData, ShowData, Words};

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

fn shoot(width: u32, height: u32, name: &str) {
    let surface = LAST.with(|last| last.borrow().clone()).unwrap();
    surface.set_size(PhysicalSize::new(width, height));
    slint::platform::update_timers_and_animations();
    let mut pixels = vec![Rgb8Pixel::default(); (width * height) as usize];
    surface.draw_if_needed(|renderer| {
        renderer.render(&mut pixels, width as usize);
    });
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

#[test]
fn the_live_screen_of_a_show_should_draw() {
    let Some(show) = std::env::var_os("XHAPE_SHOW").map(PathBuf::from) else {
        return;
    };
    slint::platform::set_platform(Box::new(Headless)).unwrap();
    let scratch = std::env::temp_dir().join("xhape-live-test");
    let app = App::new(Paths {
        data: scratch.join("data"),
        logs: scratch.join("logs"),
        cache: scratch.join("cache"),
    });
    let state = app.project_open(show).unwrap();
    let window = EditorWindow::new().unwrap();
    window.show().unwrap();
    common::feed_faceplate(&window, &state.project, &state.active);
    window.set_live(true);
    window.set_show_name(state.project.name.as_str().into());
    let words = window.global::<Words>();
    let plain = |key: &str| words.invoke_label(key.into()).to_string();
    let with = |key: &str, value: &str| words.invoke_label1(key.into(), value.into()).to_string();
    let say = Say {
        plain: &plain,
        with: &with,
    };
    let timeline = TimelineView::default();
    timeline.attach(&window);
    timeline.bar(&window, &state.project, &state.active, false, &plain);
    let mut live = LiveView::default();
    live.attach(&window);
    let (width, height) = (1280, 800);
    let has_setlists = !state.project.setlists.is_empty();

    // Before the cues are read.
    live.set_flags(&window, false, false, has_setlists, &say);
    live.draw(&window, &say);
    shoot(width, height, "c5-loading.png");

    let cues = app.live_cues(&state.project).unwrap();
    assert!(cues.len() > 3, "the show has cues to run: {}", cues.len());
    let first = cues[0].frame;
    let stopped = app
        .live_state(&state.project, first.saturating_sub(1))
        .unwrap();
    live.set_cues(&window, cues.clone(), &say);
    assert!(live.set_state(&window, stopped, &say));
    shoot(width, height, "c5-stopped.png");
    shoot(1366, 768, "c5-stopped-compact.png");
    shoot(1440, 900, "c5-stopped-roomy.png");
    shoot(1920, 1032, "c5-stopped-wide.png");

    // Playing, between two cues: the standby cue counts down and the running ones show their bars.
    live.set_flags(&window, true, false, has_setlists, &say);
    let mid = cues[cues.len() / 2].frame + 10;
    let playing = app.live_state(&state.project, mid).unwrap();
    assert!(live.set_state(&window, playing, &say));
    shoot(width, height, "c5-playing.png");

    // Searching: the hits list under the box and the first is active.
    let data = window.global::<LiveData>();
    let word = cues[1].name.chars().take(2).collect::<String>();
    data.set_query(word.as_str().into());
    live.typed(&window, &word, &say);
    shoot(width, height, "c5-search.png");
    let (taken, frame) = live.search_key(&window, 2, &say);
    assert!(taken);
    assert!(frame.is_some(), "Enter goes to the first hit");
    assert_eq!(
        data.get_query().as_str(),
        "",
        "going to a cue empties the box"
    );

    // Nothing matches.
    data.set_query("zzzz".into());
    live.typed(&window, "zzzz", &say);
    shoot(width, height, "c5-search-none.png");
    live.search_key(&window, 3, &say);

    // A note on show, and the panic held half-way: the bar fills and letting go empties it.
    let note = cues
        .iter()
        .position(|cue| cue.kind == xhape_engine::cues::CueKind::Note)
        .unwrap();
    let shown = app
        .live_state(&state.project, cues[note].frame + 5)
        .unwrap();
    assert!(!shown.notes.is_empty(), "a note is on show");
    assert!(live.set_state(&window, shown, &say));
    shoot(width, height, "c5-notes.png");
    let at = slint::LogicalPosition::new(1222.0, 159.0);
    window
        .window()
        .dispatch_event(slint::platform::WindowEvent::PointerMoved { position: at });
    window
        .window()
        .dispatch_event(slint::platform::WindowEvent::PointerPressed {
            position: at,
            button: slint::platform::PointerEventButton::Left,
        });
    slint::platform::update_timers_and_animations();
    std::thread::sleep(std::time::Duration::from_millis(350));
    shoot(width, height, "c5-holding.png");
    window
        .window()
        .dispatch_event(slint::platform::WindowEvent::PointerReleased {
            position: at,
            button: slint::platform::PointerEventButton::Left,
        });

    // Locked, and a smaller window.
    live.set_flags(&window, true, true, has_setlists, &say);
    shoot(width, height, "c5-locked.png");
    shoot(1366, 768, "c5-locked-small.png");
}

/// A prepared show: the head with GO, the running order and the cue sidebar, the dialogs, the menu of a cue and the
/// compact density. The state of the show is made by hand (an output needs a device) out of the real cues and
/// running order of the show; the shots go to `c5b-*.png`.
#[test]
fn a_prepared_show_should_draw() {
    use xhape_app::show::ShowState;
    use xhape_engine::output::Position;
    use xhape_engine::show::{GoAction, ShowStatus, ShowTick};
    use xhape_engine::transport::TransportState;
    use xhape_project::ShowEdit;

    let Some(show) = std::env::var_os("XHAPE_SHOW").map(PathBuf::from) else {
        return;
    };
    slint::platform::set_platform(Box::new(Headless)).unwrap();
    let scratch = std::env::temp_dir().join("xhape-show-test");
    let app = App::new(Paths {
        data: scratch.join("data"),
        logs: scratch.join("logs"),
        cache: scratch.join("cache"),
    });
    let mut state = app.project_open(show).unwrap();
    // A setlist of the timelines of the show, with notes and a wait on one entry.
    let timeline = state.project.timelines[0].id.clone();
    state = app
        .show_edit(
            state.project,
            ShowEdit::AddSetlist {
                name: "Summer tour".into(),
            },
        )
        .unwrap();
    let list = state.project.setlists[0].id.clone();
    for _ in 0..4 {
        state = app
            .show_edit(
                state.project,
                ShowEdit::AddEntry {
                    setlist_id: list.clone(),
                    timeline_id: timeline.clone(),
                },
            )
            .unwrap();
    }
    let mut entry = state.project.setlists[0].entries[1].clone();
    entry.name = "Second song".into();
    entry.notes = "Wait for the lights, then count in four.".into();
    entry.transition = xhape_project::Transition::After { milliseconds: 1500 };
    state = app
        .show_edit(
            state.project,
            ShowEdit::SetEntry {
                setlist_id: list.clone(),
                entry,
            },
        )
        .unwrap();
    let mut omitted = state.project.setlists[0].entries[3].clone();
    omitted.omitted = true;
    state = app
        .show_edit(
            state.project,
            ShowEdit::SetEntry {
                setlist_id: list.clone(),
                entry: omitted,
            },
        )
        .unwrap();
    let project = state.project.clone();

    let window = EditorWindow::new().unwrap();
    window.show().unwrap();
    common::feed_faceplate(&window, &state.project, &state.active);
    window.set_live(true);
    window.set_show_name(project.name.as_str().into());
    let words = window.global::<Words>();
    let plain = |key: &str| words.invoke_label(key.into()).to_string();
    let with = |key: &str, value: &str| words.invoke_label1(key.into(), value.into()).to_string();
    let say = Say {
        plain: &plain,
        with: &with,
    };
    let timeline_view = TimelineView::default();
    timeline_view.attach(&window);
    timeline_view.bar(&window, &project, &state.active, false, &plain);
    let mut live = LiveView::default();
    live.attach(&window);
    let mut view = ShowView::default();
    view.attach(&window);
    view.read(&window, &project, &say);
    let (width, height) = (1280, 800);

    // Not prepared yet: the setlist is chosen and prepared from the card.
    let cues = app.live_cues(&project).unwrap();
    live.set_flags(&window, false, false, true, &say);
    live.set_cues(&window, cues.clone(), &say);
    shoot(width, height, "c5b-choose.png");

    // Prepared, on its second entry, playing between two cues.
    let sheet = xhape_project::show::overview(&project).remove(0);
    let mid = cues[cues.len() / 2].frame + 10;
    let make = |status: ShowStatus, go: GoAction, transport: TransportState| ShowState {
        marks: Vec::new(),
        sends_failed: false,
        setlist_name: sheet.name.clone(),
        running_order: sheet.progress(&project.setlists[0].entries[1].id, false),
        live: app.live_state(&project, mid).unwrap(),
        start: 0,
        setlist_id: list.clone(),
        entry_id: project.setlists[0].entries[1].id.clone(),
        timeline_id: timeline.clone(),
        name: "Second song".into(),
        notes: project.setlists[0].entries[1].notes.clone(),
        next: Some("Timeline 1".into()),
        tick: ShowTick {
            entry: 1,
            status,
            go,
            turn: 0,
            devamp_pending: false,
            control: None,
        },
        position: Position {
            state: transport,
            frame: mid,
            position_samples: 0,
            device_lost: false,
            ltc_lost: 0,
            mtc_lost: 0,
            metronome_lost: false,
            operator_lost: false,
            clock_unpaced: false,
        },
        frame_rate: xhape_project::FrameRate::Fps25,
        cues: cues.clone(),
        duration_frames: None,
        duration_text: Some("00:03:41".into()),
    };
    let ready = make(ShowStatus::Ready, GoAction::Start, TransportState::Stopped);
    view.draw(&window, Some(&ready), &say);
    live.set_state(&window, ready.live.clone(), &say);
    shoot(1366, 768, "c5b-prepared-compact.png");
    shoot(1440, 900, "c5b-prepared-roomy.png");
    shoot(1920, 1032, "c5b-prepared-wide.png");
    shoot(width, height, "c5b-prepared.png");
    assert!(window.global::<xhape_ui::ShowData>().get_prepared());

    // A right click on a cue of the sidebar opens its menu.
    let at = slint::LogicalPosition::new(1100.0, 300.0);
    window
        .window()
        .dispatch_event(slint::platform::WindowEvent::PointerMoved { position: at });
    window
        .window()
        .dispatch_event(slint::platform::WindowEvent::PointerPressed {
            position: at,
            button: slint::platform::PointerEventButton::Right,
        });
    slint::platform::update_timers_and_animations();
    shoot(width, height, "c5b-cue-menu.png");
    window
        .window()
        .dispatch_event(slint::platform::WindowEvent::PointerReleased {
            position: at,
            button: slint::platform::PointerEventButton::Right,
        });
    window
        .window()
        .dispatch_event(slint::platform::WindowEvent::KeyPressed {
            text: slint::platform::Key::Escape.into(),
        });

    // Under way, and waiting for GO.
    let waiting = make(
        ShowStatus::Waiting,
        GoAction::Resume,
        TransportState::Playing,
    );
    view.draw(&window, Some(&waiting), &say);
    shoot(width, height, "c5b-playing.png");

    // The dialogs.
    window.global::<ShowData>().set_managing(true);
    view.draw(&window, None, &say);
    view.read(&window, &project, &say);
    shoot(width, height, "c5b-setlists.png");
    shoot(1366, 768, "c5b-setlists-compact.png");
    window.global::<ShowData>().set_managing(false);

    let report = xhape_engine::preflight::Report {
        orders: 3,
        ready: 1,
        errors: 1,
        warnings: 1,
        issues: vec![
            xhape_engine::preflight::Issue {
                code: xhape_engine::preflight::IssueCode::Ungenerated,
                area: xhape_engine::preflight::Area::Operator,
                blocking: false,
                timeline_id: Some(timeline.clone()),
                timeline_name: Some("Song".into()),
                order_id: Some("o".into()),
                name: "Welcome everyone".into(),
                frame: Some(100),
            },
            xhape_engine::preflight::Issue {
                code: xhape_engine::preflight::IssueCode::MidiPortMissing,
                area: xhape_engine::preflight::Area::Midi,
                blocking: true,
                timeline_id: Some(timeline.clone()),
                timeline_name: Some("Song".into()),
                order_id: None,
                name: "Lights".into(),
                frame: None,
            },
        ],
    };
    view.report(&window, &report, &say);
    window.global::<ShowData>().set_checking(true);
    shoot(width, height, "c5b-check.png");
    window.global::<ShowData>().set_checking(false);

    // The editor at the small size: Live without a show, and Edit.
    view.draw(&window, None, &say);
    live.set_state(&window, app.live_state(&project, mid).unwrap(), &say);
    shoot(1366, 768, "c5b-live-compact.png");
    window.set_live(false);
    let mut edit = TimelineView::default();
    edit.attach(&window);
    edit.load(&window, &project, &state.active, &plain);
    shoot(1366, 768, "c5b-edit-compact.png");
}
